import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { ErogamescapeLinkDialog } from "./ErogamescapeLinkDialog";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import {
  GameFileRequest,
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
 * on the window: shows which executable it registers and lets the title be changed first.
 */
export function GameFileRegistration() {
  const { t } = useTranslation();
  const { values } = useSettingsSnapshot();
  const [state, setState] = useState<State | null>(null);
  const [title, setTitle] = useState("");
  const [registering, setRegistering] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [linkGameId, setLinkGameId] = useState<string | null>(null);
  const request = useRef(0);
  const registeringRef = useRef(false);

  useEffect(() => {
    async function inspect(paths: readonly string[]) {
      // A file chosen while one is being registered waits for that registration.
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
        setState({ status: "ready", path, file, error: null });
      } catch (error) {
        if (id !== request.current) return;
        if (gameFileErrorKey(error) === "default") console.error("Failed to inspect game file:", error);
        setState({ status: "failed", error: gameFileErrorKey(error) });
      }
    }
    function handleRequest(event: Event) {
      if (event instanceof GameFileRequest) void inspect(event.paths);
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
          if (payload.type === "enter" || payload.type === "over") {
            setDragging(true);
          } else {
            setDragging(false);
            if (payload.type === "drop" && payload.paths.length > 0) requestGameFileRegistration(payload.paths);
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
      {linkGameId && <ErogamescapeLinkDialog gameId={linkGameId} onClose={() => setLinkGameId(null)} />}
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
            {state?.status === "ready" && (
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
            {state?.status !== "ready" && (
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

/** The home screen's way to choose a game's executable or shortcut in a file dialog. */
export function GameFileFeature() {
  const { t } = useTranslation();
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState(false);

  async function pick() {
    setPicking(true);
    setError(false);
    try {
      const path = await invoke<string | null>("pick_game_file", { filterName: t("home.gameFile.filter") });
      if (path !== null) requestGameFileRegistration([path]);
    } catch (reason) {
      console.error("Failed to choose a game file:", reason);
      setError(true);
    } finally {
      setPicking(false);
    }
  }

  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.gameFile.title")}</h2>
      <p className="text-sm whitespace-pre-line text-muted-foreground">{t("home.gameFile.description")}</p>
      <Button disabled={picking} onClick={() => void pick()}>
        {t("home.gameFile.choose")}
      </Button>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.gameFile.errors.dialog_error")}
        </p>
      )}
    </section>
  );
}
