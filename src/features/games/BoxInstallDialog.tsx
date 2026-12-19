import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { boxInstallErrorKey, type InstalledExecutable } from "./boxInstall";

const POLL_INTERVAL = 2000;
/** An installer may end before the program it hands over to starts, so one look is not enough. */
const ENDED_POLLS = 3;

type Phase = "installing" | "searching" | "choosing";

/**
 * Waits for an installer running in a new box, then registers one of the executables it left
 * there. Stays open until the game is registered or the installation is given up.
 */
export function BoxInstallDialog({
  boxName,
  onClose,
  onRegistered,
}: {
  boxName: string;
  onClose: () => void;
  onRegistered: (gameId: string, save: boolean) => void;
}) {
  const { t } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const [phase, setPhase] = useState<Phase>("installing");
  const [executables, setExecutables] = useState<readonly InstalledExecutable[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [titleEdited, setTitleEdited] = useState(false);
  const [save, setSave] = useState(true);
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const searching = useRef(false);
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

  async function discard() {
    setBusy(true);
    setError(null);
    try {
      await invoke("discard_box_install", { boxName });
      onClose();
    } catch (reason) {
      console.error("Failed to delete the box of an installation:", reason);
      setError(boxInstallErrorKey(reason));
      setBusy(false);
    }
  }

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
        if (!open && !busy && phase !== "searching") setStopping((current) => !current);
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">
            {t(stopping ? "games.boxInstall.stopTitle" : "games.boxInstall.title", { box: boxName })}
          </Dialog.Title>
          {stopping && (
            <>
              <p className="text-sm text-muted-foreground">{t("games.boxInstall.stopDescription")}</p>
              {errorText}
              <div className="flex flex-wrap justify-end gap-2">
                <Button type="button" variant="outline" disabled={busy} onClick={() => setStopping(false)}>
                  {t("games.boxInstall.back")}
                </Button>
                <Button type="button" variant="outline" disabled={busy} onClick={onClose}>
                  {t("games.boxInstall.keepBox")}
                </Button>
                <Button type="button" variant="destructive" disabled={busy} onClick={() => void discard()}>
                  {t("games.boxInstall.deleteBox")}
                </Button>
              </div>
            </>
          )}
          {!stopping && phase !== "choosing" && (
            <p role="status" className="text-sm whitespace-pre-line">
              {t(`games.boxInstall.${phase}`)}
            </p>
          )}
          {!stopping && phase === "installing" && (
            <div className="flex flex-wrap justify-end gap-2">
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
                  <fieldset disabled={busy}>
                    <legend className="mb-1 text-sm font-medium">{t("games.boxInstall.choose")}</legend>
                    <div className="max-h-[35vh] overflow-y-auto">
                      {executables.map((executable) => (
                        <label
                          key={executable.executablePath}
                          className="flex items-start gap-2 rounded-md p-2 text-sm hover:bg-muted"
                        >
                          <input
                            type="radio"
                            name="installed-executable"
                            className="mt-0.5 size-4 shrink-0 accent-primary"
                            checked={executable.executablePath === chosen}
                            onChange={() => choose(executable)}
                          />
                          <span className="min-w-0">
                            <span className="font-medium break-all">
                              {executable.virtualPath.slice(executable.virtualPath.lastIndexOf("\\") + 1)}
                            </span>
                            {executable.likely && (
                              <span className="ml-2 rounded border border-border px-1 text-xs text-muted-foreground">
                                {t("games.boxInstall.likely")}
                              </span>
                            )}
                            <span className="block text-xs break-all text-muted-foreground">
                              {executable.virtualPath}
                            </span>
                          </span>
                        </label>
                      ))}
                    </div>
                  </fieldset>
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
