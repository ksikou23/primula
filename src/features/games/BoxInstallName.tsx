import { useEffect, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { GameData } from "@/gameData";
import { boxNameTitles } from "./boxInstall";
import { boxSnapshotErrorKey } from "./boxSnapshotProgress";

async function suggestNames(gameId: string) {
  // Read anew, as the game may just have been linked.
  const { games } = await invoke<GameData>("get_game_data_snapshot");
  const game = games.find((item) => item.gameId === gameId);
  if (!game) return [];
  return invoke<string[]>("suggest_box_names", { titles: await boxNameTitles(game), aliases: game.vndbAliases });
}

/** Names the box of a game just installed, which has a temporary name until then. */
export function BoxInstallName({
  gameId,
  boxName,
  onNamed,
}: {
  gameId: string;
  boxName: string;
  /** Called with the box's name, whether or not it was changed. */
  onNamed: (boxName: string) => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const [suggestions, setSuggestions] = useState<readonly string[]>([]);
  const [suggesting, setSuggesting] = useState(true);
  const [renaming, setRenaming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const trimmed = name.trim();

  useEffect(() => {
    let active = true;
    suggestNames(gameId)
      .catch((reason: unknown) => {
        console.error("Failed to suggest a box name:", reason);
        return [];
      })
      .then((suggested) => {
        if (!active) return;
        // A name entered meanwhile is kept.
        setName((current) => current || (suggested[0] ?? boxName));
        setSuggestions(suggested);
        setSuggesting(false);
      });
    return () => {
      active = false;
    };
  }, [gameId, boxName]);

  async function rename() {
    if (renaming || !trimmed) return;
    if (trimmed === boxName) {
      onNamed(boxName);
      return;
    }
    setRenaming(true);
    setError(null);
    try {
      await invoke("rename_box", { boxName, boxId: null, newName: trimmed });
      onNamed(trimmed);
    } catch (reason) {
      console.error("Failed to name the box of an installed game:", reason);
      setError(boxSnapshotErrorKey(reason, "games.boxSnapshots.renameBoxError"));
      setRenaming(false);
    }
  }

  return (
    <Dialog.Root
      open
      disablePointerDismissal
      onOpenChange={(open) => {
        if (!open && !renaming) onNamed(boxName);
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("games.boxInstall.nameTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm whitespace-pre-line text-muted-foreground">
            {t("games.boxInstall.nameDescription", { box: boxName })}
          </Dialog.Description>
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              void rename();
            }}
          >
            <label className="space-y-1">
              <span className="text-sm font-medium">{t("games.boxInstall.boxName")}</span>
              <Input
                value={name}
                maxLength={32}
                autoFocus
                disabled={renaming}
                placeholder={suggesting ? t("games.boxInstall.suggesting") : undefined}
                onChange={(event) => setName(event.target.value)}
              />
              <span className="block text-sm text-muted-foreground">{t("games.boxSnapshots.boxNameHint")}</span>
            </label>
            {suggestions.length > 1 && (
              <div role="group" aria-label={t("games.boxInstall.nameSuggestions")} className="flex flex-wrap gap-2">
                {suggestions.map((suggestion) => (
                  <Button
                    key={suggestion}
                    type="button"
                    variant="outline"
                    size="sm"
                    aria-pressed={suggestion === trimmed}
                    className="aria-pressed:border-primary"
                    disabled={renaming}
                    onClick={() => setName(suggestion)}
                  >
                    {suggestion}
                  </Button>
                ))}
              </div>
            )}
            {error !== null && (
              <p role="alert" className="text-sm text-destructive">
                {t(error)}
              </p>
            )}
            {renaming && (
              <p role="status" className="text-sm text-muted-foreground">
                {t("games.boxSnapshots.renamingBox")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button type="button" variant="outline" disabled={renaming} onClick={() => onNamed(boxName)}>
                {t("games.boxInstall.nameKeep")}
              </Button>
              <Button type="submit" disabled={renaming || !trimmed}>
                {t("games.boxInstall.nameSave")}
              </Button>
            </div>
          </form>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
