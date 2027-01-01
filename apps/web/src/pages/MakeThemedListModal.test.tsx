import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Route, Routes } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { collectionUrl, playlistUrl } from "@/lib/urls";
import { LocationDisplay, mockApi, renderWithProviders } from "@/test/render";
import { MakeThemedListModal } from "./MakeThemedListModal";

function open({ ai = false, admin = false, shows = false } = {}) {
  const onClose = vi.fn();
  const requests = mockApi({
    "GET /api/themed": () => ({ ai, max_length: 100, max_prompt: 200 }),
    "POST /api/themed": () => ({ playlist_id: 77, title: "Christmas episodes", item_count: 6, by_ai: ai }),
    "POST /api/libraries/5/collections/themed": () => ({
      collection_id: 31,
      title: "Holly Jolly",
      item_count: 12,
      by_ai: ai,
    }),
  });
  renderWithProviders(
    <>
      <Routes>
        <Route
          path="/"
          element={<MakeThemedListModal libraryId={5} shows={shows} allowCollection={admin} onClose={onClose} />}
        />
      </Routes>
      <LocationDisplay />
    </>,
    { route: "/" },
  );
  return { onClose, requests };
}

describe("MakeThemedListModal", () => {
  it("makes a playlist of what fits the words and opens it", async () => {
    const user = userEvent.setup();
    const { onClose, requests } = open({ shows: true });
    expect(screen.getByRole("dialog", { name: "Make a playlist" })).toBeInTheDocument();
    const make = screen.getByRole("button", { name: "Make it" });
    expect(make).toBeDisabled();
    expect(screen.queryByRole("radiogroup")).not.toBeInTheDocument();
    expect(await screen.findByText("Pley looks for these words.")).toBeInTheDocument();

    const prompt = screen.getByLabelText("What should it hold?");
    expect(prompt).toHaveAttribute("placeholder", "Christmas episodes");
    await user.type(prompt, "  Christmas episodes ");
    await user.selectOptions(screen.getByLabelText("Length"), "10");
    await user.click(make);

    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(playlistUrl(77)));
    expect(requests.find((r) => r.method === "POST")).toMatchObject({
      path: "/api/themed",
      body: { library_id: 5, prompt: "Christmas episodes", length: 10 },
    });
    expect(onClose).toHaveBeenCalled();
  });

  it("makes an administrator's collection of the library, or their playlist", async () => {
    const user = userEvent.setup();
    const { requests } = open({ admin: true, ai: true });
    expect(screen.getByRole("dialog", { name: "Make a collection" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: /A collection/ })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: /Your playlist/ })).toHaveTextContent("for you alone");
    expect(await screen.findByText(/sent to the AI service/)).toBeInTheDocument();

    await user.type(screen.getByLabelText("What should it hold?"), "Christmas movies");
    await user.click(screen.getByRole("button", { name: "Make it" }));
    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(collectionUrl(31)));
    expect(requests.find((r) => r.method === "POST")).toMatchObject({
      path: "/api/libraries/5/collections/themed",
      body: { prompt: "Christmas movies", length: 25 },
    });
  });
});
