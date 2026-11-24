import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./index.css";
import i18n, { initializeLanguage } from "./i18n";
import { initializeSettings } from "./settings";
import { initializeTheme } from "./theme";
import { SettingsFolderButton } from "./features/settings/general/SettingsFolderButton";

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

async function start() {
  try {
    await initializeSettings();
    await initializeLanguage();
    initializeTheme();
    root.render(
      <React.StrictMode>
        <React.Suspense fallback={null}>
          <App />
        </React.Suspense>
      </React.StrictMode>,
    );
  } catch (error) {
    console.error("Failed to load settings:", error);
    root.render(<div className="space-y-4 p-4">
      <p role="alert">{i18n.t("common.settingsLoadError")}</p>
      <SettingsFolderButton />
    </div>);
  }
}

void start();
