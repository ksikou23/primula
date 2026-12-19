import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { boxSnapshotErrorKey } from "./boxSnapshotProgress";
import { runBoxOperation } from "./boxOperation";
import { isInstaller } from "./boxInstall";
import { BoxInstallDialog } from "./BoxInstallDialog";
import { BoxInstallName } from "./BoxInstallName";
import { BoxInstallStart } from "./BoxInstallStart";
import { GameLinkDialog } from "./GameLinkDialog";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import {
  GameFileRequest,
  fileDropTaker,
  gameFileErrorKey,
  gameFileRequests,
  requestGameFileRegistration,
  type GameFile,
} from "./gameFileRequests";

type State =
  | { status: "inspecting"; path: string }
  | { status: "failed"; error: string }
  | { status: "ready"; path: string; file: GameFile; error: string | null }
  | { status: "registered" };

/**
 * Registers a game from an executable or a shortcut, chosen in a file dialog or dropped anywhere
 * on the window: shows which executable it registers and lets the title be changed first. An
 * installer is run in a Sandboxie box of its own instead, or a folder copied into one,
 * and the game registered from there.
 */
export function GameFileRegistration() {
  const { t } = useTranslation();
  const { values, sandboxie } = useSettingsSnapshot();
  const [state, setState] = useState<State | null>(null);
  const [title, setTitle] = useState("");
  const [registering, setRegistering] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [linkGameId, setLinkGameId] = useState<string | null>(null);
  const [install, setInstall] = useState(false);
  const [installBox, setInstallBox] = useState<{ boxName: string; copyFrom: string | null } | null>(null);
  /** The installed game whose box is named, and then saved, once the game has been linked. */
  const [unnamed, setUnnamed] = useState<{ gameId: string; boxName: string; save: boolean } | null>(null);
  const request = useRef(0);
  const registeringRef = useRef(false);

  useEffect(() => {
    async function inspect(paths: readonly string[], installing: boolean) {
      // A file chosen while one is being registered or installed is left out.
      if (registeringRef.current) return;
      const id = ++request.current;
      if (paths.length !== 1) {
        setState({ status: "failed", error: "multiple_files" });
        return;
      }
      const path = paths[0];
      setState({ status: "inspecting", path });
      try {
        const file = await invoke<GameFile>("inspect_game_file", { path });
        if (id !== request.current) return;
        setTitle(file.title);
        setInstall(installing || Boolean(file.copied) || isInstaller(file.executablePath));
        setState({ status: "ready", path, file, error: null });
      } catch (error) {
        if (id !== request.current) return;
        if (gameFileErrorKey(error) === "default") console.error("Failed to inspect game file:", error);
        setState({ status: "failed", error: gameFileErrorKey(error) });
      }
    }
    function handleRequest(event: Event) {
      if (event instanceof GameFileRequest) void inspect(event.paths, event.install);
    }
    gameFileRequests.addEventListener("request", handleRequest);
    return () => gameFileRequests.removeEventListener("request", handleRequest);
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    async function subscribe() {
      try {
        const stop = await getCurrentWebview().onDragDropEvent(({ payload }) => {
          const taker = fileDropTaker();
          const over = payload.type === "enter" || payload.type === "over";
          setDragging(over && !taker);
          taker?.onDragging(over);
          if (payload.type === "drop" && payload.paths.length > 0) {
            if (taker) taker.onDrop(payload.paths);
            else requestGameFileRegistration(payload.paths);
          }
        });
        if (cancelled) stop();
        else unlisten = stop;
      } catch (error) {
        console.error("Failed to subscribe to dropped files:", error);
      }
    }
    void subscribe();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  function close() {
    if (registeringRef.current) return;
    request.current++;
    setState(null);
  }

  function installStarted(boxName: string, copyFrom: string | null) {
    request.current++;
    setState(null);
    setInstallBox({ boxName, copyFrom });
    registeringRef.current = true;
  }

  function closeInstall() {
    registeringRef.current = false;
    setInstallBox(null);
  }

  function installed(gameId: string, save: boolean) {
    if (!installBox) return;
    // Other files are left out until the box has its name.
    setInstallBox(null);
    setUnnamed({ gameId, boxName: installBox.boxName, save });
    gameRegistrationEvents.dispatchEvent(new Event("change"));
    if (values.erogamescapeOnRegistration) setLinkGameId(gameId);
  }

  function named(boxName: string) {
    if (!unnamed) return;
    registeringRef.current = false;
    setUnnamed(null);
    setState({ status: "registered" });
    if (unnamed.save) void saveInstalled(unnamed.gameId, boxName);
  }

  async function saveInstalled(gameId: string, boxName: string) {
    const result = await runBoxOperation(
      boxName,
      "create",
      async () => {
        await invoke("create_box_snapshot", { gameId, label: t("games.boxInstall.versionLabel") });
        return "games.boxSnapshots.created";
      },
      (reason) => boxSnapshotErrorKey(reason, "games.boxSnapshots.createError"),
      (message) => ({ title: t("games.boxSnapshots.notificationTitle", { box: boxName }), body: t(message) }),
    );
    if (result === "done") return;
    // Saved when the game first ends instead.
    invoke("plan_first_version", { gameId }).catch((reason: unknown) => {
      console.error("Failed to plan the first version of a box:", reason);
    });
  }

  async function register() {
    if (state?.status !== "ready" || registeringRef.current) return;
    registeringRef.current = true;
    setRegistering(true);
    setState({ ...state, error: null });
    try {
      // The dialog shows every failure, so the home screen needs no notice for it.
      const gameId = await trackErogamescapeOperation(
        () => invoke<string>("register_game_file", { path: state.path, title }),
        { reportFailure: false },
      );
      gameRegistrationEvents.dispatchEvent(new Event("change"));
      if (values.erogamescapeOnRegistration) {
        setState(null);
        setLinkGameId(gameId);
      } else {
        setState({ status: "registered" });
      }
    } catch (error) {
      const key = gameFileErrorKey(error);
      if (key === "default") console.error("Failed to register game file:", error);
      if (key === "duplicate") gameRegistrationEvents.dispatchEvent(new Event("change"));
      setState({ ...state, error: key });
    } finally {
      registeringRef.current = false;
      setRegistering(false);
    }
  }

  const installing = install && Boolean(sandboxie?.enabled);

  return (
    <>
      {dragging && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-3 z-40 flex items-center justify-center rounded-xl border-2 border-dashed border-primary bg-background/80"
        >
          <p className="text-lg font-semibold">{t("home.gameFile.dropHint")}</p>
        </div>
      )}
      {linkGameId && <GameLinkDialog gameId={linkGameId} onClose={() => setLinkGameId(null)} />}
      {unnamed && !linkGameId && <BoxInstallName gameId={unnamed.gameId} boxName={unnamed.boxName} onNamed={named} />}
      {installBox && <BoxInstallDialog {...installBox} onClose={closeInstall} onRegistered={installed} />}
      <Dialog.Root
        open={state !== null}
        onOpenChange={(open) => {
          if (!open) close();
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{t("home.gameFile.dialogTitle")}</Dialog.Title>
            {state?.status === "inspecting" && (
              <p role="status" className="text-sm text-muted-foreground">
                {t("home.gameFile.inspecting")}
              </p>
            )}
            {state?.status === "failed" && (
              <p role="alert" className="text-sm text-destructive">
                {t(`home.gameFile.errors.${state.error}`)}
              </p>
            )}
            {state?.status === "registered" && (
              <p role="status" className="text-sm">
                {t("home.registered")}
              </p>
            )}
            {state?.status === "ready" && sandboxie?.enabled && !state.file.copied && (
              <fieldset className="flex flex-col gap-2" disabled={registering}>
                <legend className="sr-only">{t("games.boxInstall.action")}</legend>
                {[false, true].map((value) => (
                  <label key={String(value)} className="flex items-start gap-2 text-sm">
                    <input
                      type="radio"
                      name="game-file-action"
                      className="mt-0.5 size-4 shrink-0 accent-primary"
                      checked={install === value}
                      onChange={() => setInstall(value)}
                    />
                    <span>
                      {t(value ? "games.boxInstall.install" : "games.boxInstall.registerOnly")}
                      <span className="block text-muted-foreground">
                        {t(value ? "games.boxInstall.installHint" : "games.boxInstall.registerOnlyHint")}
                      </span>
                    </span>
                  </label>
                ))}
              </fieldset>
            )}
            {state?.status === "ready" && installing && (
              <>
                <div className="space-y-1">
                  <p className="text-sm font-medium">
                    {t(state.file.copied ? "games.boxInstall.copySource" : "games.boxInstall.installer")}
                  </p>
                  <p className="text-sm break-all text-muted-foreground">{state.file.executablePath}</p>
                </div>
                {state.file.copied && <p className="text-sm text-muted-foreground">{t("games.boxInstall.copyHint")}</p>}
                {state.file.installer && (
                  <p className="text-sm">{t("games.boxInstall.installerInFolder", { name: state.file.installer })}</p>
                )}
                <BoxInstallStart
                  key={state.path}
                  path={state.path}
                  copied={Boolean(state.file.copied)}
                  onStarting={(starting) => {
                    registeringRef.current = starting;
                    setRegistering(starting);
                  }}
                  onStarted={(boxName) => installStarted(boxName, state.file.copied ? state.path : null)}
                  onCancel={close}
                />
              </>
            )}
            {state?.status === "ready" && !installing && state.file.copied && (
              <p role="alert" className="text-sm text-destructive">
                {t("games.boxInstall.copyNeedsSandboxie")}
              </p>
            )}
            {state?.status === "ready" && !installing && !state.file.copied && (
              <form
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                  event.preventDefault();
                  void register();
                }}
              >
                <div className="space-y-1">
                  <p className="text-sm font-medium">{t("home.gameFile.executable")}</p>
                  <p className="text-sm break-all text-muted-foreground">{state.file.executablePath}</p>
                </div>
                {state.file.shortcutArguments && (
                  <p className="text-sm text-muted-foreground">{t("home.gameFile.argumentsIgnored")}</p>
                )}
                <label className="space-y-1">
                  <span className="text-sm font-medium">{t("home.gameFile.gameTitle")}</span>
                  <Input
                    autoFocus
                    value={title}
                    disabled={registering}
                    onChange={(event) => setTitle(event.target.value)}
                  />
                </label>
                {state.error !== null && (
                  <p role="alert" className="text-sm text-destructive">
                    {t(`home.gameFile.errors.${state.error}`)}
                  </p>
                )}
                <div className="flex justify-end gap-2">
                  <Button type="button" variant="outline" disabled={registering} onClick={close}>
                    {t("common.cancel")}
                  </Button>
                  <Button type="submit" disabled={registering || title.trim() === ""}>
                    {t("home.registerGame")}
                  </Button>
                </div>
              </form>
            )}
            {(state?.status !== "ready" || (state.file.copied && !installing)) && (
              <div className="flex justify-end">
                <Button type="button" variant="outline" autoFocus onClick={close}>
                  {t("common.close")}
                </Button>
              </div>
            )}
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
