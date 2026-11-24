import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { GameThumbnail } from "../games/GameThumbnail";
import type { GameDetails } from "../games/GameDetailFeature";
import { formatPlaytime, type PlaytimeSettings, type PlaytimeStatus } from "../playtime/playtime";

type RunningGame = {
  gameId: string;
  title: string | null;
  executablePath: string;
  linkedId: number | null;
};

type RunningGamesResult = {
  games: RunningGame[];
  incomplete: boolean;
};

type RunningGamesState =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: RunningGamesResult };

const displayRefreshInterval = 1000;

export function RunningGames({ onOpenGame }: { onOpenGame: (gameId: string, initialGame?: GameDetails) => void }) {
  const { t } = useTranslation();
  const [state, setState] = useState<RunningGamesState>({ status: "loading" });
  const [settings, setSettings] = useState<PlaytimeSettings | null>(null);
  const [playtime, setPlaytime] = useState<PlaytimeStatus | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);
  const [retry, setRetry] = useState(0);
  const [thumbnailRevisions, setThumbnailRevisions] = useState<Record<string, number>>({});
  const [thumbnailResync, setThumbnailResync] = useState(0);
  const showRunningError = useDelayedNotice(state.status === "error" && state.error !== "unsupported_platform");
  const showPlaytimeError = useDelayedNotice(playtimeError);

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: number | undefined;
    let failed = false;

    function disconnect(stop: UnlistenFn) {
      void Promise.resolve().then(stop).catch((error: unknown) => {
        console.error("Failed to unsubscribe from running game thumbnail updates:", error);
      });
    }

    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          setThumbnailRevisions((current) => {
            const next = { ...current };
            for (const id of payload) next[id] = (next[id] ?? 0) + 1;
            return next;
          });
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        if (failed) setThumbnailResync((current) => current + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to running game thumbnail updates:", error);
        failed = true;
        retry = window.setTimeout(() => void connect(), 10_000);
      }
    }

    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) window.clearTimeout(retry);
      if (unlisten) disconnect(unlisten);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let loading = false;
    let needsRefresh = true;
    async function load() {
      if (loading) {
        return;
      }
      loading = true;
      try {
        if (needsRefresh) {
          await invoke("refresh_running_games_for_update");
          needsRefresh = false;
        }
        const result = await invoke<RunningGamesState>("get_running_games");
        if (!cancelled) {
          setState(result);
        }
        try {
          const [nextPlaytime, nextSettings] = await Promise.all([
            invoke<PlaytimeStatus>("get_playtime_status"),
            invoke<PlaytimeSettings>("get_playtime_settings"),
          ]);
          if (!cancelled) {
            setPlaytime(nextPlaytime);
            setSettings(nextSettings);
            setPlaytimeError(false);
          }
        } catch (error) {
          if (!cancelled) {
            console.error("Failed to retrieve playtime:", error);
            setPlaytimeError(true);
          }
        }
      } catch (error) {
        if (!cancelled) {
          if (error === "unsupported_platform") {
            needsRefresh = false;
          } else {
            console.error("Failed to retrieve running games:", error);
          }
          setState({ status: "error", error: error === "unsupported_platform" ? error : "running_games_error" });
        }
      } finally {
        loading = false;
      }
    }

    void load();
    const timer = window.setInterval(() => void load(), displayRefreshInterval);
    function onVisibilityChange() {
      if (document.visibilityState === "visible") {
        void load();
      }
    }
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [retry]);

  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.runningGamesTitle")}</h2>
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("home.runningGamesLoading")}
        </p>
      ) : state.status === "error" ? (
        state.error !== "unsupported_platform" && !showRunningError ? (
          <p role="status" className="text-sm text-muted-foreground">{t("home.runningGamesLoading")}</p>
        ) : <div className="space-y-2">
          <p role="alert" className="text-sm text-destructive">
            {t(state.error === "unsupported_platform" ? "home.runningGamesUnsupported" : "home.runningGamesError")}
          </p>
          {state.error !== "unsupported_platform" && <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>}
        </div>
      ) : (
        <>
          {showPlaytimeError && (
            <p role="alert" className="text-sm text-destructive">{t("playtime.statusError")}</p>
          )}
          {state.result.games.length > 0 ? (
            <ul className="space-y-2">
              {state.result.games.map((game) => {
                const time = playtime?.games.find((item) => item.gameId === game.gameId);
                return (
                <li key={game.gameId} className="flex items-center gap-3 rounded-lg border border-border bg-card p-4 text-card-foreground">
                  <GameThumbnail
                    gameId={game.gameId}
                    revision={`${thumbnailResync}-${thumbnailRevisions[game.gameId] ?? 0}`}
                    compact
                  />
                  <div className="min-w-0">
                    <button type="button" className="break-words text-left underline-offset-4 hover:underline focus-visible:underline"
                      onClick={() => onOpenGame(game.gameId, {
                        title: game.title, executablePath: game.executablePath, linkedId: game.linkedId,
                      })}>{game.title ?? t("games.unknownTitle")}</button>
                    {!playtimeError && (time && settings ? (
                        <div className="mt-1 text-sm text-muted-foreground tabular-nums">
                          <p>{t("playtime.total", { time: formatPlaytime(time.totalSeconds, settings, t) })}</p>
                          <p>{t("playtime.session", { time: formatPlaytime(time.sessionSeconds, settings, t) })}</p>
                        </div>
                      ) : <p className="mt-1 text-sm text-muted-foreground">{t("playtime.loading")}</p>)}
                  </div>
                </li>
                );
              })}
            </ul>
          ) : (
            <p className="text-sm text-muted-foreground">
              {t(state.result.incomplete ? "home.noConfirmedRunningGames" : "home.noRunningGames")}
            </p>
          )}
        </>
      )}
    </section>
  );
}
