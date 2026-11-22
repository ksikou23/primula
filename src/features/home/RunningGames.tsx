import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { formatPlaytime, type PlaytimeSettings, type PlaytimeStatus } from "../playtime/playtime";

type RunningGame = {
  gameId: string;
  title: string;
};

type RunningGamesResult = {
  games: RunningGame[];
  incomplete: boolean;
  titleUpdateFailed: boolean;
};

type RunningGamesState =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: RunningGamesResult; foregroundTrackingFailed: boolean };

const displayRefreshInterval = 1000;

export function RunningGames({ onOpenGame }: { onOpenGame: (gameId: string) => void }) {
  const { t } = useTranslation();
  const [state, setState] = useState<RunningGamesState>({ status: "loading" });
  const [settings, setSettings] = useState<PlaytimeSettings | null>(null);
  const [playtime, setPlaytime] = useState<PlaytimeStatus | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let loading = false;
    async function load() {
      if (loading) {
        return;
      }
      loading = true;
      try {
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
          console.error("Failed to retrieve running games:", error);
          setState({ status: "error", error: "running_games_error" });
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
  }, []);

  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.runningGamesTitle")}</h2>
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("home.runningGamesLoading")}
        </p>
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.error === "unsupported_platform" ? "home.runningGamesUnsupported" : "home.runningGamesError")}
        </p>
      ) : (
        <>
          {state.foregroundTrackingFailed && (
            <p role="alert" className="text-sm text-destructive">
              {t("home.foregroundTrackingError")}
            </p>
          )}
          {state.result.incomplete && (
            <p role="alert" className="text-sm text-destructive">
              {t("home.runningGamesIncomplete")}
            </p>
          )}
          {state.result.titleUpdateFailed && (
            <p role="alert" className="text-sm text-destructive">
              {t("home.latestWindowTitleUpdateError")}
            </p>
          )}
          {playtimeError && (
            <p role="alert" className="text-sm text-destructive">{t("playtime.statusError")}</p>
          )}
          {state.result.games.length > 0 ? (
            <ul className="space-y-2">
              {state.result.games.map((game) => {
                const time = playtime?.games.find((item) => item.gameId === game.gameId);
                return (
                <li key={game.gameId} className="rounded-lg border border-border bg-card p-4 text-card-foreground">
                  <button type="button" className="break-words text-left underline-offset-4 hover:underline focus-visible:underline"
                    onClick={() => onOpenGame(game.gameId)}>{game.title}</button>
                  {!playtimeError && (time && settings ? (
                      <div className="mt-1 text-sm text-muted-foreground tabular-nums">
                        <p>{t("playtime.total", { time: formatPlaytime(time.totalSeconds, settings, t) })}</p>
                        <p>{t("playtime.session", { time: formatPlaytime(time.sessionSeconds, settings, t) })}</p>
                      </div>
                    ) : <p className="mt-1 text-sm text-muted-foreground">{t("playtime.loading")}</p>)}
                </li>
                );
              })}
            </ul>
          ) : !state.result.incomplete ? (
            <p className="text-sm text-muted-foreground">{t("home.noRunningGames")}</p>
          ) : null}
        </>
      )}
    </section>
  );
}
