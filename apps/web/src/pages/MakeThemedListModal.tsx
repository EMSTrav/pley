import { useState, type FormEvent } from "react";
import { useNavigate } from "react-router";
import { useTranslation } from "react-i18next";
import { Layers, ListVideo, Sparkles } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useMakeThemedList, useThemedInfo } from "@/api/lists";
import type { Id } from "@/api/types";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Field, Select, TextInput } from "@/components/ui";
import { cn } from "@/lib/cn";
import { collectionUrl, playlistUrl } from "@/lib/urls";

const LENGTHS = [10, 25, 50, 100];

type Keep = "playlist" | "collection";

const KEEPS: { value: Keep; icon: typeof Layers }[] = [
  { value: "collection", icon: Layers },
  { value: "playlist", icon: ListVideo },
];

/**
 * Make a list of a movie or TV library's movies or episodes that fit a few
 * words: one of the user's playlists or, for an administrator, a collection
 * of the library's movies or shows.
 */
export function MakeThemedListModal({
  onClose,
  libraryId,
  shows,
  allowCollection,
}: {
  onClose: () => void;
  libraryId: Id;
  /** A TV library: playlists hold its episodes, collections its shows. */
  shows: boolean;
  allowCollection: boolean;
}) {
  const { t } = useTranslation(["pages", "common"]);
  const navigate = useNavigate();
  const toast = useToast();
  const info = useThemedInfo();
  const make = useMakeThemedList(libraryId);
  const [keep, setKeep] = useState<Keep>(allowCollection ? "collection" : "playlist");
  const [prompt, setPrompt] = useState("");
  const [length, setLength] = useState(25);
  const ai = info.data?.ai ?? false;
  const kind = shows ? "shows" : "movies";

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    const words = prompt.trim();
    if (!words) return;
    make.mutate(
      { keep, prompt: words, length },
      {
        onSuccess: (made) => {
          toast.success(t("makeThemed.made", { title: made.title, count: made.item_count }));
          onClose();
          if (made.collection_id !== undefined) void navigate(collectionUrl(made.collection_id));
          else if (made.playlist_id !== undefined) void navigate(playlistUrl(made.playlist_id));
        },
        onError: (err) => toast.error(errorMessage(err)),
      },
    );
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={allowCollection ? t("makeThemed.titleAdmin") : t("makeThemed.title")}
      locked={make.isPending}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={make.isPending}>
            {t("common:actions.cancel")}
          </Button>
          <Button
            variant="primary"
            type="submit"
            form="make-themed"
            icon={<Sparkles className="size-4" />}
            loading={make.isPending}
            disabled={!prompt.trim()}
          >
            {make.isPending ? t("makeThemed.making") : t("makeThemed.make")}
          </Button>
        </>
      }
    >
      <form id="make-themed" onSubmit={onSubmit} className="space-y-4">
        <p className="text-sm text-muted">{ai ? t("makeThemed.describeAi") : t("makeThemed.describe")}</p>
        <Field
          label={t("makeThemed.prompt")}
          htmlFor="make-themed-prompt"
          hint={ai ? t("makeThemed.promptHintAi") : t("makeThemed.promptHint")}
        >
          <TextInput
            id="make-themed-prompt"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder={t(`makeThemed.example.${kind}`)}
            maxLength={info.data?.max_prompt ?? 200}
            required
            autoFocus
          />
        </Field>
        {allowCollection ? (
          <div className="space-y-1.5">
            <span className="block text-sm font-medium text-fg">{t("makeThemed.keep")}</span>
            <div className="grid gap-2" role="radiogroup" aria-label={t("makeThemed.keep")}>
              {KEEPS.map(({ value, icon: Icon }) => (
                <button
                  key={value}
                  type="button"
                  role="radio"
                  aria-checked={keep === value}
                  onClick={() => setKeep(value)}
                  className={cn(
                    "flex items-start gap-3 rounded-md border px-3 py-2.5 text-left transition-colors",
                    keep === value ? "border-accent bg-accent/10" : "border-border hover:border-border-strong",
                  )}
                >
                  <Icon className="mt-0.5 size-4 shrink-0 text-accent" />
                  <span>
                    <span className="block text-sm font-medium text-fg">{t(`makeThemed.keeps.${value}.label`)}</span>
                    <span className="block text-xs text-muted">{t(`makeThemed.keeps.${value}.${kind}`)}</span>
                  </span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
        <Field label={t("makeThemed.length")} htmlFor="make-themed-length">
          <Select id="make-themed-length" value={length} onChange={(e) => setLength(Number(e.target.value))}>
            {LENGTHS.map((n) => (
              <option key={n} value={n}>
                {t("makeThemed.upTo", { length: n })}
              </option>
            ))}
          </Select>
        </Field>
      </form>
    </Modal>
  );
}
