import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ItemSummary, PersonSummary, User } from "../../src/api/types";
import type { KeyValue } from "../../src/auth/tokens";
import type { Platform } from "../../src/platform";
import { AppState } from "../../src/state";
import { UiContext, type Ui } from "../../src/ui/context";
import { FocusManager } from "../../src/ui/focus";
import { Input } from "../../src/ui/input";
import { AppContext } from "../../src/ui/screens/common";
import { SearchScreen } from "../../src/ui/screens/search";
import type { Entry } from "../../src/ui/shell/navigator";

/** Search's rows: the libraries' titles, people, then the movies and shows found by their tagline and summary, last. */

function memoryStore(): KeyValue {
  const kept = new Map<string, string>();
  return {
    get: (k) => kept.get(k) ?? null,
    set: (k, v) => void kept.set(k, v),
    remove: (k) => void kept.delete(k),
  };
}

const SERVER = "http://pley.test";

const item = (id: number, kind: string, title: string): ItemSummary =>
  ({ id, kind, title, user_state: { watched: false, position_ms: 0, play_count: 0 } }) as ItemSummary;

type Answer = { items: ItemSummary[]; people?: PersonSummary[]; channels?: []; about?: ItemSummary[] };

let detach: (() => void) | null = null;
let root: HTMLElement | null = null;

function setup(answer: Answer) {
  document.body.innerHTML = "";
  root = document.createElement("div");
  document.body.appendChild(root);
  const platform = { name: "tizen", clientId: "test", storage: memoryStore() } as unknown as Platform;
  const app = new AppState(platform, () => Promise.reject(new Error("no network in tests")));
  const api = {
    server: SERVER,
    search: () => Promise.resolve(answer),
    prefetch: () => Promise.resolve(),
  };
  (app.api as { value: unknown }).value = api;
  app.server.value = SERVER;
  app.me.value = { id: 1 } as User;
  const focus = new FocusManager();
  focus.setPage(root);
  const input = new Input(focus);
  detach = input.attach(document);
  const images = { url: (u: string) => u, ready: () => null, isMissing: () => false, is: () => false, load: () => () => undefined };
  const ui = {
    focus,
    input,
    nav: { open: () => undefined, pop: () => true },
    api,
    images,
    toast: () => undefined,
    claim: (el: HTMLElement, _fid: string | null, initial: boolean) => {
      const current = focus.current;
      if (initial && focus.inScope(el) && !(current && current.isConnected && focus.inScope(current))) focus.focus(el);
    },
    toRail: () => false,
    scale: 1,
    tier: "high",
    reducedMotion: false,
  } as unknown as Ui;
  const entry: Entry = { key: { name: "search", query: "ocean" }, id: 1, memory: null, state: {} };
  act(() =>
    render(
      <AppContext.Provider value={app}>
        <UiContext.Provider value={ui}>
          <SearchScreen entry={entry} query="ocean" />
        </UiContext.Provider>
      </AppContext.Provider>,
      root!,
    ),
  );
  const settle = async () => {
    act(() => void vi.advanceTimersByTime(300));
    await act(async () => {
      for (let i = 0; i < 10; i++) await Promise.resolve();
    });
  };
  const press = (key: "down" | "up") => {
    act(() => input.dispatch(key, "down", false));
    act(() => input.dispatch(key, "up", false));
  };
  const headers = () => [...root!.querySelectorAll(".search-rows .row-header")].map((h) => h.textContent);
  return { settle, press, headers, focus, root: root! };
}

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  detach?.();
  detach = null;
  if (root) act(() => render(null, root!));
  root = null;
  vi.useRealTimers();
});

describe("search", () => {
  it("shows the titles found by their summary in a row of their own, last, which Down reaches", async () => {
    const t = setup({
      items: [item(1, "movie", "Ocean's Eleven")],
      people: [{ id: 70, name: "Ocean Vuong" } as PersonSummary],
      about: [item(2, "movie", "The Abyss"), item(3, "show", "Deep Water")],
    });
    await t.settle();
    t.press("down");
    expect(t.focus.current?.getAttribute("data-fid")).toBe("movie/1");
    t.press("down");
    expect(t.focus.current?.getAttribute("data-fid")).toBe("people/70");
    t.press("down");
    expect(t.focus.current?.getAttribute("data-fid")).toBe("about/2");
    expect(t.headers()).toEqual(["Movies", "People", "In their summaries"]);
  });

  it("counts the titles found by their summary alone as results", async () => {
    const t = setup({ items: [], people: [], about: [item(2, "movie", "The Abyss")] });
    await t.settle();
    expect(t.headers()).toEqual(["In their summaries"]);
    expect(t.root.textContent).not.toContain("No results");
  });

  it("shows no such row for an older server, which leaves them out", async () => {
    const t = setup({ items: [], people: [] });
    await t.settle();
    expect(t.headers()).toEqual([]);
    expect(t.root.textContent).toContain("No results for “ocean”");
  });
});
