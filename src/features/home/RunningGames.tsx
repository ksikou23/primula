import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";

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
  | { status: "error"; unsupported: boolean }
  | { status: "loaded"; result: RunningGamesResult };

const refreshInterval = 5000;

export function RunningGames() {
  const { t } = useTranslation();
  const [state, setState] = useState<RunningGamesState>({ status: "loading" });

  useEffect(() => {
    let cancelled = false;
    let loading = false;
    let pending = false;

    async function load() {
      if (loading) {
        return;
      }
      loading = true;
      try {
        const result = await invoke<RunningGamesResult>("list_running_games");
        if (!cancelled && !pending) {
          setState({ status: "loaded", result });
        }
      } catch (error) {
        if (!cancelled && !pending) {
          if (error !== "unsupported_platform") {
            console.error("Failed to retrieve running games:", error);
          }
          setState({ status: "error", unsupported: error === "unsupported_platform" });
        }
      } finally {
        loading = false;
        if (!cancelled && pending) {
          pending = false;
          void load();
        }
      }
    }

    function onRegistrationChange() {
      if (loading) {
        pending = true;
      } else {
        void load();
      }
    }

    gameRegistrationEvents.addEventListener("change", onRegistrationChange);
    void load();
    const timer = window.setInterval(() => void load(), refreshInterval);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      gameRegistrationEvents.removeEventListener("change", onRegistrationChange);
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
          {t(state.unsupported ? "home.runningGamesUnsupported" : "home.runningGamesError")}
        </p>
      ) : (
        <>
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
          {state.result.games.length > 0 ? (
            <ul className="space-y-2">
              {state.result.games.map((game) => (
                <li key={game.gameId} className="rounded-lg border border-border bg-card p-4 text-card-foreground">
                  {game.title}
                </li>
              ))}
            </ul>
          ) : !state.result.incomplete ? (
            <p className="text-sm text-muted-foreground">{t("home.noRunningGames")}</p>
          ) : null}
        </>
      )}
    </section>
  );
}
