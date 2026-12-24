import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { useSettingsSnapshot } from "@/settings";
import { watchBackendChanges } from "@/lib/backendChanges";
import { refreshRunningGames, useRunningGamesSnapshot, type RunningGame } from "../games/runningGames";
import { GameThumbnail } from "../games/GameThumbnail";
import { TakeScreenshotButton } from "../screenshots/TakeScreenshotButton";
import { useGameTitle } from "../games/useGameTitle";
import { RunningGameAudio, type RunningGameAudioReading, type RunningGameAudioState } from "./RunningGameAudio";
import type { InitialGameDetails } from "../games/GameDetailFeature";
import { formatClock, formatPlaytime, type PlaytimeStatus } from "../playtime/playtime";

/**
 * Volumes rarely change outside Primula, and then mostly while another window is in front, so the audio is read
 * again whenever Primula's window regains focus or background muting starts or finishes, and only occasionally
 * otherwise.
 */
const audioRefreshInterval = 5000;

/** The running games, or nothing while there are none. */
export function RunningGames({
  thumbnailRevision,
  onOpenGame,
}: {
  thumbnailRevision: (gameId: string) => string;
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
}) {
  const { t, i18n } = useTranslation();
  const state = useRunningGamesSnapshot();
  const gameTitle = useGameTitle();
  const { playtime: settings } = useSettingsSnapshot();
  const [playtime, setPlaytime] = useState<PlaytimeStatus | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);
  const [retry, setRetry] = useState(0);
  const [focusing, setFocusing] = useState<Set<string>>(() => new Set());
  const [focusErrors, setFocusErrors] = useState<Record<string, { title: string; message: string }>>({});
  const focusingRef = useRef(new Set<string>());
  const [exitTarget, setExitTarget] = useState<{ game: RunningGame; title: string } | null>(null);
  const [exiting, setExiting] = useState<Set<string>>(() => new Set());
  const showRunningError = useDelayedNotice(state.status === "error" && state.error !== "unsupported_platform");
  const showPlaytimeError = useDelayedNotice(playtimeError);
  const [audioReadings, setAudioReadings] = useState<Record<string, RunningGameAudioReading>>({});
  const runningGameKey = state.status === "loaded" ? state.result.games.map((game) => game.gameId).join(",") : "";

  // Reads every running game's audio in one request, which shares the costly process and audio session lookups.
  useEffect(() => {
    if (!runningGameKey) return;
    const gameIds = runningGameKey.split(",");
    let cancelled = false;
    let loading = false;
    // A request made while one is in flight runs after it, since the change may come after that reading.
    let reloadPending = false;
    let unlisten: UnlistenFn | undefined;
    async function load() {
      if (loading) {
        reloadPending = true;
        return;
      }
      loading = true;
      reloadPending = false;
      const requestedAt = Date.now();
      let results: RunningGameAudioReading["result"][];
      try {
        results = await invoke<({ audio: RunningGameAudioState } | { error: string })[]>("get_running_games_audio", {
          gameIds,
        });
      } catch (error) {
        results = gameIds.map(() => ({ error }));
      } finally {
        loading = false;
      }
      if (cancelled) return;
      setAudioReadings(
        Object.fromEntries(
          gameIds.map((gameId, index) => [
            gameId,
            { requestedAt, result: results[index] ?? { error: "audio_unavailable" } },
          ]),
        ),
      );
      if (reloadPending) void load();
    }

    void load();
    // Skips reads while the app is hidden, and catches up as soon as it is shown again.
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, audioRefreshInterval);
    function onVisibilityChange() {
      if (document.visibilityState === "visible") void load();
    }
    function onFocus() {
      void load();
    }
    document.addEventListener("visibilitychange", onVisibilityChange);
    window.addEventListener("focus", onFocus);
    listen("background-audio-changed", () => {
      if (document.visibilityState === "visible") void load();
    })
      .then((stop) => {
        if (cancelled) void Promise.resolve().then(stop);
        else unlisten = stop;
      })
      .catch((error: unknown) => {
        // The periodic reads still show the change, only later.
        console.error("Failed to subscribe to background audio changes:", error);
      });
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("focus", onFocus);
      if (unlisten) void Promise.resolve().then(unlisten);
    };
  }, [runningGameKey]);

  // The playtime is shown in minutes, so it is read when the backend saves it, about once a minute while a game is
  // played, when counting stops or resumes for lack of input, and when the running games change or the window is
  // looked at again.
  useEffect(() => {
    if (!runningGameKey) return;
    let cancelled = false;
    let shown: string | undefined;
    async function load() {
      try {
        const nextPlaytime = await invoke<PlaytimeStatus>("get_playtime_status");
        if (cancelled) return true;
        const json = JSON.stringify([
          nextPlaytime.games,
          nextPlaytime.inputIdle,
          nextPlaytime.idleSince,
          nextPlaytime.idleHandling,
        ]);
        if (json !== shown) {
          shown = json;
          setPlaytime(nextPlaytime);
        }
        setPlaytimeError(false);
        return true;
      } catch (error) {
        if (cancelled) return true;
        console.error("Failed to retrieve playtime:", error);
        setPlaytimeError(true);
        return false;
      }
    }
    const stop = watchBackendChanges(["playtime-saved", "playtime-idle-changed"], load, { reloadOnFocus: true });
    return () => {
      cancelled = true;
      stop();
    };
  }, [retry, runningGameKey]);

  async function showGame(game: RunningGame) {
    if (focusingRef.current.has(game.gameId)) return;
    focusingRef.current.add(game.gameId);
    setFocusing(new Set(focusingRef.current));
    setFocusErrors((current) => {
      const next = { ...current };
      delete next[game.gameId];
      return next;
    });
    try {
      await invoke("show_running_game", { gameId: game.gameId });
    } catch (error) {
      console.error("Failed to show running game:", error);
      setFocusErrors((current) => ({
        ...current,
        [game.gameId]: {
          title: gameTitle(game.gameId, game.title) ?? t("games.unknownTitle"),
          message:
            error === "not_found"
              ? "games.launchNotFound"
              : error === "launch_in_progress"
                ? "games.launchInProgress"
                : "games.focusError",
        },
      }));
    } finally {
      focusingRef.current.delete(game.gameId);
      setFocusing(new Set(focusingRef.current));
    }
  }

  async function exitGame(game: RunningGame, title: string, force: boolean) {
    setExitTarget(null);
    setExiting((current) => new Set(current).add(game.gameId));
    setFocusErrors((current) => {
      const next = { ...current };
      delete next[game.gameId];
      return next;
    });
    try {
      await invoke("exit_running_game", { gameId: game.gameId, force });
    } catch (error) {
      console.error("Failed to exit running game:", error);
      // The game ended on its own in the meantime, which is what was asked.
      if (error !== "game_not_running") {
        setFocusErrors((current) => ({
          ...current,
          [game.gameId]: {
            title,
            message:
              error === "not_found"
                ? "games.launchNotFound"
                : error === "launch_in_progress"
                  ? "games.launchInProgress"
                  : error === "game_terminate_denied"
                    ? "home.exitGameDenied"
                    : error === "game_terminate_timeout"
                      ? "home.exitGameTimeout"
                      : force
                        ? "home.terminateGameError"
                        : "home.closeGameError",
          },
        }));
      }
    } finally {
      setExiting((current) => {
        const next = new Set(current);
        next.delete(game.gameId);
        return next;
      });
      void refreshRunningGames();
    }
  }

  const nothingToShow =
    state.status === "loading" ||
    (state.status === "error" && state.error !== "unsupported_platform" && !showRunningError) ||
    (state.status === "loaded" && state.result.games.length === 0 && !state.result.incomplete);
  if (nothingToShow && Object.keys(focusErrors).length === 0) return null;

  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.runningGamesTitle")}</h2>
      {Object.entries(focusErrors).map(([gameId, error]) => (
        <div key={gameId} role="alert" className="flex items-center justify-between gap-4 text-sm text-destructive">
          <span>
            {error.title}: {t(error.message)}
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() =>
              setFocusErrors((current) => {
                const next = { ...current };
                delete next[gameId];
                return next;
              })
            }
          >
            {t("common.close")}
          </Button>
        </div>
      ))}
      {nothingToShow ? null : state.status === "error" ? (
        <div className="space-y-2">
          <p role="alert" className="text-sm text-destructive">
            {t(state.error === "unsupported_platform" ? "home.runningGamesUnsupported" : "home.runningGamesError")}
          </p>
          {state.error !== "unsupported_platform" && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                void refreshRunningGames();
                setRetry((value) => value + 1);
              }}
            >
              {t("audio.retry")}
            </Button>
          )}
        </div>
      ) : (
        <>
          {showPlaytimeError && (
            <p role="alert" className="text-sm text-destructive">
              {t("playtime.statusError")}
            </p>
          )}
          {state.result.games.length > 0 ? (
            <ul className="space-y-2">
              {state.result.games.map((game) => {
                const time = playtime?.games.find((item) => item.gameId === game.gameId);
                const title = gameTitle(game.gameId, game.title);
                return (
                  <li
                    key={game.gameId}
                    className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-card p-4 text-card-foreground"
                  >
                    <GameThumbnail gameId={game.gameId} revision={thumbnailRevision(game.gameId)} compact />
                    <div className="min-w-0 flex-1">
                      <button
                        type="button"
                        className="break-words text-left underline-offset-4 hover:underline focus-visible:underline"
                        onClick={() =>
                          onOpenGame(game.gameId, {
                            title,
                            executablePath: game.executablePath,
                            linkedId: game.linkedId,
                            initialRunning: true,
                          })
                        }
                      >
                        {title ?? t("games.unknownTitle")}
                      </button>
                      {!playtimeError &&
                        (time && settings ? (
                          <div className="mt-1 text-sm text-muted-foreground tabular-nums">
                            <p>{t("playtime.total", { time: formatPlaytime(time.totalSeconds, settings, t) })}</p>
                            <p>{t("playtime.session", { time: formatPlaytime(time.sessionSeconds, settings, t) })}</p>
                            {time.unconfirmedSeconds >= 60 && (
                              <p>
                                {t("playtime.unconfirmed", {
                                  time: formatPlaytime(time.unconfirmedSeconds, settings, t),
                                })}
                              </p>
                            )}
                            {playtime?.inputIdle && playtime.idleSince && (
                              <p className="mt-2 whitespace-pre-line">
                                {t(
                                  playtime.idleHandling === "include" ? "playtime.idleInclude" : "playtime.idleExclude",
                                  {
                                    since: formatClock(playtime.idleSince, i18n.resolvedLanguage ?? i18n.language),
                                    time: formatPlaytime(time.idleSeconds, settings, t),
                                  },
                                )}
                              </p>
                            )}
                          </div>
                        ) : (
                          <p className="mt-1 text-sm text-muted-foreground">{t("playtime.loading")}</p>
                        ))}
                    </div>
                    <div className="flex max-w-full flex-col items-end gap-2">
                      <div className="flex flex-wrap items-start justify-end gap-2">
                        <TakeScreenshotButton gameId={game.gameId} title={title ?? t("games.unknownTitle")} />
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={focusing.has(game.gameId)}
                          onClick={() => void showGame(game)}
                          aria-label={t("home.showGame", { title: title ?? t("games.unknownTitle") })}
                        >
                          {t("home.showGameLabel")}
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={exiting.has(game.gameId)}
                          onClick={() => setExitTarget({ game, title: title ?? t("games.unknownTitle") })}
                          aria-label={t("home.exitGame", { title: title ?? t("games.unknownTitle") })}
                        >
                          {t("home.exitGameLabel")}
                        </Button>
                      </div>
                      <RunningGameAudio
                        gameId={game.gameId}
                        title={title ?? t("games.unknownTitle")}
                        reading={audioReadings[game.gameId]}
                      />
                    </div>
                  </li>
                );
              })}
            </ul>
          ) : (
            <p className="text-sm text-muted-foreground">{t("home.noConfirmedRunningGames")}</p>
          )}
        </>
      )}
      <AlertDialog.Root
        open={exitTarget !== null}
        onOpenChange={(open) => {
          if (!open) setExitTarget(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t("home.exitGameTitle", { title: exitTarget?.title ?? "" })}
            </AlertDialog.Title>
            <AlertDialog.Description render={<div />} className="space-y-2 text-sm text-muted-foreground">
              <p>{t("home.closeGameHint")}</p>
              <p>{t("home.terminateGameHint")}</p>
            </AlertDialog.Description>
            <div className="flex flex-wrap justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="outline"
                onClick={() => exitTarget && void exitGame(exitTarget.game, exitTarget.title, false)}
              >
                {t("home.closeGame")}
              </Button>
              <Button
                type="button"
                variant="destructive"
                onClick={() => exitTarget && void exitGame(exitTarget.game, exitTarget.title, true)}
              >
                {t("home.terminateGame")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
