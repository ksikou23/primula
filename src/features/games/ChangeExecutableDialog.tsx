import { useEffect, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ExecutableChoice } from "./ExecutableChoice";
import { boxInstallErrorKey, type InstalledExecutable } from "./boxInstall";

/** Makes a game launched in a box another executable of that box, keeping its records. */
export function ChangeExecutableDialog({
  gameId,
  current,
  onClose,
  onChanged,
}: {
  gameId: string;
  /** Where the programs in the box see the executable the game has now. */
  current: string;
  onClose: () => void;
  onChanged: (virtualPath: string) => void;
}) {
  const { t } = useTranslation();
  const [executables, setExecutables] = useState<readonly InstalledExecutable[] | null>(null);
  const [chosen, setChosen] = useState<InstalledExecutable | null>(null);
  const [changing, setChanging] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    invoke<InstalledExecutable[]>("list_game_executables", { gameId })
      .then((found) => {
        if (!active) return;
        setExecutables(found);
        setChosen(found.find((item) => item.virtualPath.toLowerCase() === current.toLowerCase()) ?? null);
      })
      .catch((reason: unknown) => {
        console.error("Failed to list the executables in a game's box:", reason);
        if (active) setError(boxInstallErrorKey(reason));
      });
    return () => {
      active = false;
    };
  }, [gameId, current]);

  async function change() {
    if (!chosen) return;
    setChanging(true);
    setError(null);
    try {
      onChanged(await invoke<string>("change_game_executable", { gameId, path: chosen.executablePath }));
    } catch (reason) {
      console.error("Failed to change the executable of a game:", reason);
      setError(boxInstallErrorKey(reason));
      setChanging(false);
    }
  }

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open && !changing) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("games.boxInstall.changeTitle")}</Dialog.Title>
          <p className="text-sm text-muted-foreground">{t("games.boxInstall.changeDescription")}</p>
          {executables === null && error === null && (
            <p role="status" className="text-sm">
              {t("games.boxInstall.searching")}
            </p>
          )}
          {executables?.length === 0 && <p className="text-sm">{t("games.boxInstall.noExecutables")}</p>}
          {executables !== null && executables.length > 0 && (
            <ExecutableChoice
              executables={executables}
              chosen={chosen?.executablePath ?? null}
              current={current}
              disabled={changing}
              onChoose={setChosen}
              onTry={(path) => invoke("run_file_in_game_box", { gameId, path })}
            />
          )}
          {error !== null && (
            <p role="alert" className="text-sm text-destructive">
              {t(error)}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" variant="outline" disabled={changing} onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={changing || chosen === null || chosen.virtualPath.toLowerCase() === current.toLowerCase()}
              onClick={() => void change()}
            >
              {t("games.boxInstall.change")}
            </Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
