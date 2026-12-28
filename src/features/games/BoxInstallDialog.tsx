import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { BoxSnapshotProgress } from "./boxSnapshotProgress";
import { ExecutableChoice } from "./ExecutableChoice";
import { boxInstallErrorKey, type InstalledExecutable } from "./boxInstall";

const POLL_INTERVAL = 2000;
/** An installer may end before the program it hands over to starts, so one look is not enough. */
const ENDED_POLLS = 3;

type Phase = "copying" | "copyFailed" | "installing" | "searching" | "choosing";

/**
 * Waits for an installer running in a new box, or copies the game's folder into the box, then
 * registers one of the executables found there. Stays open until the game is registered or the installation is given up.
 */
export function BoxInstallDialog({
  boxName,
  copyFrom,
  onClose,
  onRegistered,
}: {
  boxName: string;
  /** The folder to copy into the box; null for an installer running in it. */
  copyFrom: string | null;
  onClose: () => void;
  onRegistered: (gameId: string, save: boolean) => void;
}) {
  const { t } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const [phase, setPhase] = useState<Phase>(copyFrom === null ? "installing" : "copying");
  const [executables, setExecutables] = useState<readonly InstalledExecutable[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [titleEdited, setTitleEdited] = useState(false);
  const [save, setSave] = useState(true);
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const searching = useRef(false);
  const copyStarted = useRef(false);
  const [cancelling, setCancelling] = useState(false);
  const canSave = Boolean(sandboxie?.archiveFolder);

  async function search() {
    if (searching.current) return;
    searching.current = true;
    setPhase("searching");
    setError(null);
    try {
      const found = await invoke<InstalledExecutable[]>("list_installed_executables", { boxName });
      setExecutables(found);
      setChosen(found[0]?.executablePath ?? null);
      if (!titleEdited) setTitle(found[0]?.title ?? "");
    } catch (reason) {
      console.error("Failed to list the executables installed in a box:", reason);
      setExecutables([]);
      setChosen(null);
      setError(boxInstallErrorKey(reason));
    } finally {
      searching.current = false;
      setPhase("choosing");
    }
  }

  async function copyFiles(path: string) {
    try {
      await invoke("copy_into_box", { boxName, path });
    } catch (reason) {
      // The box is gone either way.
      if (reason === "cancelled") {
        onClose();
        return;
      }
      console.error("Failed to copy a game into a box:", reason);
      setError(boxInstallErrorKey(reason));
      setPhase("copyFailed");
      return;
    }
    await search();
  }

  function cancelCopy() {
    setCancelling(true);
    invoke("cancel_box_copy").catch((reason: unknown) => {
      console.error("Failed to cancel copying a game into a box:", reason);
      setCancelling(false);
    });
  }

  useEffect(() => {
    if (copyFrom === null || copyStarted.current) return;
    copyStarted.current = true;
    void copyFiles(copyFrom);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the copy starts once
  }, [copyFrom]);

  useEffect(() => {
    // Nothing moves on while the player decides whether to give up.
    if (phase !== "installing" || stopping) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    let seen = false;
    let idle = 0;
    async function poll() {
      try {
        const running = await invoke<boolean>("is_box_install_running", { boxName });
        if (!active) return;
        seen ||= running;
        idle = running ? 0 : idle + 1;
        if (seen && idle >= ENDED_POLLS) {
          void search();
          return;
        }
      } catch (reason) {
        console.error("Failed to check whether an installer is running:", reason);
      }
      if (active) timer = setTimeout(() => void poll(), POLL_INTERVAL);
    }
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the title cannot be edited while this waits, so `search` is current
  }, [boxName, phase, stopping]);

  async function register() {
    if (chosen === null || busy) return;
    setBusy(true);
    setError(null);
    try {
      const gameId = await trackErogamescapeOperation(
        () => invoke<string>("register_installed_game", { boxName, path: chosen, title }),
        { reportFailure: false },
      );
      onRegistered(gameId, canSave && save);
    } catch (reason) {
      console.error("Failed to register a game installed in a box:", reason);
      setError(boxInstallErrorKey(reason));
      setBusy(false);
    }
  }

  async function stop(deleteBox: boolean) {
    setBusy(true);
    setError(null);
    try {
      await invoke("stop_box_install", { boxName, deleteBox });
      onClose();
    } catch (reason) {
      console.error("Failed to stop an installation in a box:", reason);
      setError(boxInstallErrorKey(reason));
      setBusy(false);
    }
  }

  async function openExplorer() {
    setError(null);
    try {
      await invoke("open_explorer_in_box", { boxName });
    } catch (reason) {
      console.error("Failed to open Explorer in a box:", reason);
      setError(boxInstallErrorKey(reason));
    }
  }

  const explorerButton = (
    <Button type="button" variant="outline" disabled={busy} className="mr-auto" onClick={() => void openExplorer()}>
      {t("games.boxInstall.explorer")}
    </Button>
  );

  function choose(executable: InstalledExecutable) {
    setChosen(executable.executablePath);
    if (!titleEdited) setTitle(executable.title);
  }

  const errorText = error !== null && (
    <p role="alert" className="text-sm text-destructive">
      {t(error)}
    </p>
  );

  return (
    <Dialog.Root
      open
      disablePointerDismissal
      onOpenChange={(open) => {
        // Escape asks whether to give up, and takes that back.
        if (open || busy) return;
        if (phase === "copyFailed") onClose();
        else if (phase === "installing" || phase === "choosing") setStopping((current) => !current);
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">
            {t(stopping ? "games.boxInstall.stopTitle" : "games.boxInstall.title")}
          </Dialog.Title>
          {stopping && (
            <>
              <p className="text-sm text-muted-foreground">{t("games.boxInstall.stopDescription", { box: boxName })}</p>
              {errorText}
              <div className="flex flex-wrap justify-end gap-2">
                <Button type="button" variant="outline" disabled={busy} onClick={() => setStopping(false)}>
                  {t("games.boxInstall.back")}
                </Button>
                <Button type="button" variant="outline" disabled={busy} onClick={() => void stop(false)}>
                  {t("games.boxInstall.keepBox")}
                </Button>
                <Button type="button" variant="destructive" disabled={busy} onClick={() => void stop(true)}>
                  {t("games.boxInstall.deleteBox")}
                </Button>
              </div>
            </>
          )}
          {phase === "copying" && (
            <>
              <BoxSnapshotProgress boxName={boxName} message={t("games.boxInstall.copying")} />
              <div className="flex justify-end">
                <Button type="button" variant="outline" disabled={cancelling} onClick={cancelCopy}>
                  {t("games.boxInstall.stop")}
                </Button>
              </div>
            </>
          )}
          {phase === "copyFailed" && (
            <>
              {errorText}
              <div className="flex justify-end">
                <Button type="button" variant="outline" onClick={onClose}>
                  {t("common.close")}
                </Button>
              </div>
            </>
          )}
          {!stopping && (phase === "installing" || phase === "searching") && (
            <p role="status" className="text-sm whitespace-pre-line">
              {t(`games.boxInstall.${phase}`)}
            </p>
          )}
          {!stopping && phase === "installing" && errorText}
          {!stopping && phase === "installing" && (
            <div className="flex flex-wrap justify-end gap-2">
              {explorerButton}
              <Button type="button" variant="outline" onClick={() => setStopping(true)}>
                {t("games.boxInstall.stop")}
              </Button>
              <Button type="button" onClick={() => void search()}>
                {t("games.boxInstall.finished")}
              </Button>
            </div>
          )}
          {!stopping && phase === "choosing" && (
            <form
              className="flex flex-col gap-4"
              onSubmit={(event) => {
                event.preventDefault();
                void register();
              }}
            >
              {executables.length === 0 && error === null && (
                <p className="text-sm">{t("games.boxInstall.noExecutables")}</p>
              )}
              {executables.length > 0 && (
                <>
                  <ExecutableChoice
                    executables={executables}
                    chosen={chosen}
                    disabled={busy}
                    onChoose={choose}
                    onTry={(path) => invoke("try_installed_executable", { boxName, path })}
                  />
                  <label className="space-y-1">
                    <span className="text-sm font-medium">{t("home.gameFile.gameTitle")}</span>
                    <Input
                      value={title}
                      disabled={busy}
                      onChange={(event) => {
                        setTitleEdited(true);
                        setTitle(event.target.value);
                      }}
                    />
                  </label>
                  {canSave && (
                    <label className="flex items-start gap-2 text-sm">
                      <input
                        type="checkbox"
                        className="mt-0.5 size-4 shrink-0 accent-primary"
                        checked={save}
                        disabled={busy}
                        onChange={(event) => setSave(event.currentTarget.checked)}
                      />
                      <span>
                        {t("games.boxInstall.save")}
                        <span className="block text-muted-foreground">{t("games.boxInstall.saveHint")}</span>
                      </span>
                    </label>
                  )}
                </>
              )}
              {errorText}
              <div className="flex flex-wrap justify-end gap-2">
                {explorerButton}
                <Button type="button" variant="outline" disabled={busy} onClick={() => setStopping(true)}>
                  {t("games.boxInstall.stop")}
                </Button>
                <Button type="button" variant="outline" disabled={busy} onClick={() => void search()}>
                  {t("games.boxInstall.searchAgain")}
                </Button>
                {executables.length > 0 && (
                  <Button type="submit" disabled={busy || chosen === null || title.trim() === ""}>
                    {t("home.registerGame")}
                  </Button>
                )}
              </div>
            </form>
          )}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
