import { useId, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { Pencil } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { boxSnapshotErrorKey } from "./boxSnapshotProgress";

/** Sandboxie's limit on the length of a box name. */
const MAX_BOX_NAME_LENGTH = 32;

/** Renames a box in the snapshot folder, and in Sandboxie if it is on this PC. */
export function BoxRename({
  boxName,
  boxId,
  present,
  disabled,
  onRenamed,
}: {
  boxName: string;
  boxId: string | null;
  present: boolean;
  disabled: boolean;
  onRenamed: (name: string) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [renaming, setRenaming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const trimmed = name.trim();

  async function rename() {
    if (renaming || !trimmed || trimmed === boxName) return;
    setRenaming(true);
    setError(null);
    try {
      await invoke("rename_box", { boxName, boxId, newName: trimmed });
      setOpen(false);
      onRenamed(trimmed);
    } catch (reason) {
      console.error("Failed to rename a box:", reason);
      setError(boxSnapshotErrorKey(reason, "games.boxSnapshots.renameBoxError"));
    } finally {
      setRenaming(false);
    }
  }

  const label = t("games.boxSnapshots.renameBox");
  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="icon-sm"
        disabled={disabled}
        aria-label={label}
        title={label}
        onClick={() => {
          setName(boxName);
          setError(null);
          setOpen(true);
        }}
      >
        <Pencil aria-hidden="true" />
      </Button>
      <Dialog.Root
        open={open}
        onOpenChange={(next) => {
          if (!renaming) setOpen(next);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{label}</Dialog.Title>
            <Dialog.Description className="text-sm whitespace-pre-line text-muted-foreground">
              {t(present ? "games.boxSnapshots.renameBoxHere" : "games.boxSnapshots.renameBoxArchived")}
            </Dialog.Description>
            <form
              className="space-y-4"
              onSubmit={(event) => {
                event.preventDefault();
                void rename();
              }}
            >
              <div className="space-y-1">
                <label htmlFor={id} className="text-sm">
                  {t("games.boxSnapshots.boxName")}
                </label>
                <Input
                  id={id}
                  value={name}
                  maxLength={MAX_BOX_NAME_LENGTH}
                  autoFocus
                  disabled={renaming}
                  onChange={(event) => setName(event.currentTarget.value)}
                />
                <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.boxNameHint")}</p>
              </div>
              {error && (
                <p role="alert" className="text-sm text-destructive">
                  {t(error)}
                </p>
              )}
              {renaming && (
                <p role="status" className="text-sm text-muted-foreground">
                  {t("games.boxSnapshots.renamingBox")}
                </p>
              )}
              <div className="flex justify-end gap-2">
                <Dialog.Close render={<Button type="button" variant="outline" disabled={renaming} />}>
                  {t("common.cancel")}
                </Dialog.Close>
                <Button type="submit" disabled={renaming || !trimmed || trimmed === boxName}>
                  {t("games.boxSnapshots.renameSave")}
                </Button>
              </div>
            </form>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
