import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ThumbnailSource } from "../../settings";
import { thumbnailDisplay } from "../games/thumbnailDisplay";

type Game = { gameId: string; title: string | null; running: boolean | null };
type GamePage = { games: Game[]; more: boolean; streamGameId: string | null };
type Thumbnail = { data: string; source: ThumbnailSource | null; wide: boolean };
const WINDOW_WAIT_MS = 60_000;
const WINDOW_RETRY_MS = 1_000;
const STREAM_START_RETRIES = 3;
const REQUEST_TIMEOUT_MS = 12_000;

function isThumbnail(value: unknown): value is Thumbnail {
  if (!value || typeof value !== "object" || !("data" in value) || typeof value.data !== "string"
    || !value.data.startsWith("data:image/jpeg;base64,") || !("wide" in value) || typeof value.wide !== "boolean"
    || !("source" in value)) return false;
  return value.source === null || value.source === "fanza" || value.source === "booth"
    || value.source === "dlsite" || value.source === "steam" || value.source === "exe";
}

function waitForRetry(delay: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException("Aborted", "AbortError"));
      return;
    }
    const timer = window.setTimeout(() => {
      signal.removeEventListener("abort", abort);
      resolve();
    }, delay);
    function abort() {
      window.clearTimeout(timer);
      reject(new DOMException("Aborted", "AbortError"));
    }
    signal.addEventListener("abort", abort, { once: true });
  });
}

function gamePage(value: unknown): GamePage {
  if (!value || typeof value !== "object" || !("games" in value) || !Array.isArray(value.games)
    || !("more" in value) || typeof value.more !== "boolean"
    || !("streamGameId" in value) || (value.streamGameId !== null && typeof value.streamGameId !== "string")
    || !value.games.every((game: unknown) => game && typeof game === "object"
      && "gameId" in game && typeof game.gameId === "string"
      && "title" in game && (typeof game.title === "string" || game.title === null)
      && "running" in game && (typeof game.running === "boolean" || game.running === null))) {
    throw new Error("Invalid game list response");
  }
  return { games: value.games, more: value.more, streamGameId: value.streamGameId };
}

type Props = {
  available: boolean;
  onStreamChanged: (available: boolean) => void;
  onStreamReady: () => void;
  onUnauthorized: () => void;
};

export function RemoteGames({ available, onStreamChanged, onStreamReady, onUnauthorized }: Props) {
  const { t } = useTranslation();
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<GamePage | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [listError, setListError] = useState("");
  const [notice, setNotice] = useState("");
  const [progress, setProgress] = useState("");
  const [images, setImages] = useState<Record<string, Thumbnail | null>>({});
  const [switchConfirmation, setSwitchConfirmation] = useState<{ game: Game; confirmation: string } | null>(null);
  const switchDialog = useRef<HTMLDialogElement>(null);
  const imageCache = useRef<Record<string, Thumbnail | null>>({});
  const active = useRef(true);
  const busyRef = useRef(false);
  const workflow = useRef<AbortController | null>(null);
  const availableRef = useRef(available);
  availableRef.current = available;

  useEffect(() => {
    active.current = true;
    const cancel = () => workflow.current?.abort();
    window.addEventListener("pagehide", cancel);
    return () => {
      active.current = false;
      cancel();
      window.removeEventListener("pagehide", cancel);
    };
  }, []);

  useEffect(() => {
    const dialog = switchDialog.current;
    if (!switchConfirmation || !dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    return () => {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
    };
  }, [switchConfirmation]);

  const request = useCallback(async (path: string, body: object, signal?: AbortSignal): Promise<unknown> => {
    const response = await fetch(path, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal,
    });
    if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
    if (response.status === 401) {
      onUnauthorized();
      throw new Error("unauthorized");
    }
    if (response.status === 504) throw new Error("timeout");
    if (!response.ok) {
      if (response.status === 409) {
        const result: unknown = await response.json();
        if (result && typeof result === "object" && "error" in result && typeof result.error === "string") {
          throw new Error(result.error);
        }
      }
      throw new Error(`HTTP ${response.status}`);
    }
    return response.json();
  }, [onUnauthorized]);

  const refresh = useCallback(async (signal?: AbortSignal) => {
    try {
      const result = gamePage(await request("/api/games", { offset }, signal));
      if (signal?.aborted || !active.current) return;
      setPage(result);
      setListError("");
    } catch (reason) {
      if (signal?.aborted || !active.current) return;
      console.error("Failed to load remote games:", reason);
      setListError(t("remote.gamesError"));
    }
  }, [offset, request, t]);

  async function workflowRequest(path: string, body: object, signal: AbortSignal) {
    if (signal.aborted) throw new DOMException("Aborted", "AbortError");
    const requestController = new AbortController();
    const abort = () => requestController.abort();
    let timedOut = false;
    signal.addEventListener("abort", abort, { once: true });
    const timer = window.setTimeout(() => {
      timedOut = true;
      requestController.abort();
    }, REQUEST_TIMEOUT_MS);
    try {
      return await request(path, body, requestController.signal);
    } catch (reason) {
      if (timedOut && !signal.aborted) throw new Error("timeout");
      throw reason;
    } finally {
      window.clearTimeout(timer);
      signal.removeEventListener("abort", abort);
    }
  }

  useEffect(() => {
    if (busy) return;
    const controller = new AbortController();
    let timer: number;
    const poll = async () => {
      await refresh(controller.signal);
      if (!controller.signal.aborted) timer = window.setTimeout(() => void poll(), 5000);
    };
    void poll();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [available, busy, refresh]);

  const imageIds = JSON.stringify(page?.games.map((item) => item.gameId) ?? []);
  useEffect(() => {
    const gameIds: string[] = JSON.parse(imageIds);
    if (gameIds.length === 0) return;
    const controller = new AbortController();
    async function loadImages() {
      for (const gameId of gameIds) {
        if (gameId in imageCache.current) continue;
        try {
          const value = await request("/api/games/thumbnail", { gameId }, controller.signal);
          if (controller.signal.aborted) return;
          if (!value || typeof value !== "object" || !("image" in value)
            || (value.image !== null && !isThumbnail(value.image))) {
            throw new Error("Invalid thumbnail response");
          }
          const image = value.image;
          imageCache.current[gameId] = image;
          setImages((current) => ({ ...current, [gameId]: image }));
        } catch (reason) {
          if (controller.signal.aborted) return;
          console.error("Failed to load remote thumbnail:", reason);
        }
      }
    }
    void loadImages();
    return () => controller.abort();
  }, [imageIds, request]);

  function reportActionError(reason: unknown) {
    console.error("Remote game action failed:", reason);
    const code = reason instanceof TypeError ? "unknown_outcome" : reason instanceof Error ? reason.message : "";
    const known = ["not_found", "launch_in_progress", "running_check_error", "focus_error", "window_not_found", "stream_start_failed",
      "sandboxie_disabled", "sandboxie_launch_error", "stream_already_active", "timeout", "unknown_outcome"];
    setError(t(known.includes(code) ? `remote.gameErrors.${code}` : "remote.gameActionError"));
  }

  async function startGame(game: Game, confirmation?: string) {
    if (busyRef.current || (game.running === null && (!availableRef.current || page?.streamGameId !== game.gameId))) return;
    busyRef.current = true;
    const controller = new AbortController();
    workflow.current = controller;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      setProgress(t("remote.preparingStream"));
      const prepared = await workflowRequest("/api/stream/prepare", { gameId: game.gameId, confirmation: confirmation ?? null }, controller.signal);
      if (!prepared || typeof prepared !== "object" || !("status" in prepared)
        || (prepared.status !== "active" && prepared.status !== "stopped" && prepared.status !== "inactive"
          && (prepared.status !== "confirmation_required" || !("confirmation" in prepared) || typeof prepared.confirmation !== "string"))) {
        throw new Error("Invalid stream preparation response");
      }
      if (!active.current || controller.signal.aborted) return;
      if (prepared.status === "confirmation_required" && "confirmation" in prepared && typeof prepared.confirmation === "string") {
        setSwitchConfirmation({ game, confirmation: prepared.confirmation });
        return;
      }
      if (prepared.status === "active") {
        onStreamReady();
        return;
      }
      if (prepared.status === "stopped" || availableRef.current) onStreamChanged(false);
      const deadline = Date.now() + WINDOW_WAIT_MS;
      let needsLaunch = !game.running;
      let launchCompleted = false;
      let streamStartRetries = 0;
      for (;;) {
        if (controller.signal.aborted) throw new DOMException("Aborted", "AbortError");
        try {
          if (needsLaunch) {
            setProgress(t("remote.startingGame"));
            await workflowRequest("/api/games/launch", { gameId: game.gameId }, controller.signal);
            needsLaunch = false;
            launchCompleted = true;
          }
          setProgress(t("remote.startingStream"));
          await workflowRequest("/api/stream/start", { gameId: game.gameId }, controller.signal);
          break;
        } catch (reason) {
          if (!controller.signal.aborted && reason instanceof Error && reason.message === "stream_start_failed"
            && launchCompleted && streamStartRetries < STREAM_START_RETRIES && Date.now() < deadline) {
            streamStartRetries++;
            setProgress(t("remote.waitingForWindow"));
            await waitForRetry(Math.min(WINDOW_RETRY_MS, deadline - Date.now()), controller.signal);
            if (Date.now() >= deadline) throw reason;
            continue;
          }
          if (controller.signal.aborted || !(reason instanceof Error) || reason.message !== "window_not_found"
            || Date.now() >= deadline) throw reason;
          if (!launchCompleted) needsLaunch = true;
          setProgress(t("remote.waitingForWindow"));
          await waitForRetry(Math.min(WINDOW_RETRY_MS, deadline - Date.now()), controller.signal);
          if (Date.now() >= deadline) throw reason;
        }
      }
      if (!active.current || controller.signal.aborted) return;
      onStreamReady();
    } catch (reason) {
      if (!active.current) return;
      if (controller.signal.aborted) setNotice(t("remote.launchCancelled"));
      else reportActionError(reason);
    } finally {
      if (workflow.current === controller) workflow.current = null;
      busyRef.current = false;
      if (active.current) {
        setBusy(false);
        setProgress("");
      }
    }
  }

  return <section className="remote-games">
    <h2 className="remote-games-heading">{t("remote.games")}</h2>
      {error && <p role="alert">{error}</p>}
      {listError && <p role="alert">{listError}</p>}
      {notice && <p role="status">{notice}</p>}
      {progress && <p role="status">{progress}</p>}
      {!page ? !listError && <p>{t("remote.gamesLoading")}</p> : page.games.length === 0
        ? <p>{t("remote.gamesEmpty")}</p>
        : <>
          <ul className="remote-game-grid">
            {page.games.map((item) => {
              const image = images[item.gameId];
              const display = image && thumbnailDisplay(image.source, image.wide);
              return <li key={item.gameId} className="remote-game-card">
              <button className="remote-game-cover" onClick={() => void startGame(item)}
                disabled={busy || (item.running === null && (!available || page.streamGameId !== item.gameId))}
                aria-label={t("remote.launchGameNamed", { title: item.title || t("remote.untitledGame") })}>
                {image ? <img src={image.data} alt="" loading="lazy" className={`remote-thumbnail-${display}`} />
                  : <span aria-hidden="true">▶</span>}
                <span className="remote-game-badges">
                  {item.running && <span className="remote-game-badge">{t("remote.gameRunning")}</span>}
                  {available && page.streamGameId === item.gameId && <span className="remote-game-badge remote-game-streaming">{t("remote.gameStreaming")}</span>}
                </span>
                {images[item.gameId] && <span className="remote-game-play" aria-hidden="true">▶</span>}
              </button>
              <div className="remote-game-title">{item.title || t("remote.untitledGame")}</div>
              {item.running === null && (!available || page.streamGameId !== item.gameId) && <div role="status">{t("remote.gameUnknown")}</div>}
            </li>;
            })}
          </ul>
        </>}
      <div className="controls">
        {progress && <button onClick={() => workflow.current?.abort()}>{t("remote.cancelLaunch")}</button>}
        <button disabled={busy || offset === 0} onClick={() => { setPage(null); setOffset(Math.max(0, offset - 20)); }}>{t("remote.previousGames")}</button>
        <button disabled={busy || !page?.more} onClick={() => { setPage(null); setOffset(offset + 20); }}>{t("remote.nextGames")}</button>
        <button disabled={busy} onClick={() => void refresh()}>{t("remote.refreshGames")}</button>
      </div>
      {switchConfirmation && <dialog ref={switchDialog} aria-labelledby="remote-switch-confirmation"
        onCancel={(event) => { event.preventDefault(); setSwitchConfirmation(null); }}>
        <p id="remote-switch-confirmation">{t("remote.switchConfirmation")}</p>
        <div className="controls">
          <button autoFocus onClick={() => setSwitchConfirmation(null)}>{t("remote.cancelSwitch")}</button>
          <button onClick={() => {
            const { game, confirmation } = switchConfirmation;
            setSwitchConfirmation(null);
            void startGame(game, confirmation);
          }}>{t("remote.confirmSwitch")}</button>
        </div>
      </dialog>}
  </section>;
}
