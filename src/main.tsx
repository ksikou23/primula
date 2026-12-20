import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import "./index.css";
import i18n, { initializeLanguage } from "./i18n";
import { initializeSettings } from "./settings";
import { initializeTheme } from "./theme";
import { disposeGameData, initializeGameData } from "./gameData";
import { disposeRunningGames, initializeRunningGames } from "./features/games/runningGames";
import { SettingsFolderButton } from "./features/settings/general/SettingsFolderButton";
import { AudioNotifications } from "./features/audio/AudioNotifications";
import { PlaytimeNotifications } from "./features/playtime/PlaytimeNotifications";

type StartupTimings = {
  timeOriginMs: number;
  moduleLoadedMs: number;
  settingsMs?: number;
  languageThemeMs?: number;
  databaseCheckMs?: number;
  gameDataMs?: number;
  runningGamesMs?: number;
  appCommittedMs?: number;
  outcome: "ready" | "settings_error" | "database_error";
};

const timings: StartupTimings | null = import.meta.env.DEV
  ? {
      timeOriginMs: performance.timeOrigin,
      moduleLoadedMs: performance.now(),
      outcome: "ready",
    }
  : null;

function measureStartup<T>(
  name: "settingsMs" | "languageThemeMs" | "databaseCheckMs" | "gameDataMs" | "runningGamesMs",
  operation: () => Promise<T>,
): Promise<T> {
  if (!timings) return operation();
  const started = performance.now();
  try {
    return operation().finally(() => {
      timings[name] = performance.now() - started;
    });
  } catch (error) {
    timings[name] = performance.now() - started;
    throw error;
  }
}

function reportStartup(outcome: StartupTimings["outcome"]) {
  if (!timings) return;
  timings.outcome = outcome;
  void invoke("log_startup_timings", { timings }).catch((error) => {
    console.error("Failed to report startup timings:", error);
  });
}

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

async function start() {
  try {
    await measureStartup("settingsMs", initializeSettings);
    await measureStartup("languageThemeMs", async () => {
      await initializeLanguage();
      initializeTheme();
    });
  } catch (error) {
    console.error("Failed to load settings:", error);
    root.render(
      <div className="space-y-4 p-4">
        <p role="alert">{i18n.t("common.settingsLoadError")}</p>
        <SettingsFolderButton />
      </div>,
    );
    reportStartup("settings_error");
    return;
  }

  try {
    await measureStartup("databaseCheckMs", () => invoke("check_game_database"));
    await Promise.all([
      measureStartup("gameDataMs", initializeGameData),
      measureStartup("runningGamesMs", initializeRunningGames),
    ]);
  } catch (error) {
    disposeGameData();
    disposeRunningGames();
    console.error("Failed to initialize game database:", error);
    root.render(
      <>
        <div className="px-4">
          <AudioNotifications />
          <PlaytimeNotifications />
        </div>
        <div className="space-y-4 p-4">
          <p role="alert">{i18n.t("common.databaseLoadError")}</p>
          <p>{i18n.t("common.databaseBackups")}</p>
          <SettingsFolderButton />
        </div>
      </>,
    );
    reportStartup("database_error");
    return;
  }

  let reported = false;
  const app = timings ? (
    <React.Profiler
      id="startup"
      onRender={() => {
        if (reported) return;
        reported = true;
        timings.appCommittedMs = performance.now();
        reportStartup("ready");
      }}
    >
      <App />
    </React.Profiler>
  ) : (
    <App />
  );
  root.render(
    <React.StrictMode>
      <React.Suspense fallback={null}>{app}</React.Suspense>
    </React.StrictMode>,
  );
}

void start();
