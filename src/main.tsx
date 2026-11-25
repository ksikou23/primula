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

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

async function start() {
  try {
    await initializeSettings();
    await initializeLanguage();
    initializeTheme();
  } catch (error) {
    console.error("Failed to load settings:", error);
    root.render(<div className="space-y-4 p-4">
      <p role="alert">{i18n.t("common.settingsLoadError")}</p>
      <SettingsFolderButton />
    </div>);
    return;
  }

  try {
    await invoke("check_game_database");
    await Promise.all([initializeGameData(), initializeRunningGames()]);
  } catch (error) {
    disposeGameData();
    disposeRunningGames();
    console.error("Failed to initialize game database:", error);
    root.render(<>
      <AudioNotifications />
      <PlaytimeNotifications />
      <div className="p-4"><p role="alert">{i18n.t("common.databaseLoadError")}</p></div>
    </>);
    return;
  }

  root.render(
    <React.StrictMode>
      <React.Suspense fallback={null}>
        <App />
      </React.Suspense>
    </React.StrictMode>,
  );
}

void start();
