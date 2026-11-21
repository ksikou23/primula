import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  SidebarInset,
  SidebarProvider,
} from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar } from "./components/Sidebar";
import { featureRegistry, type FeatureId } from "./features/featureRegistry";
import { PlaytimeNotifications } from "./features/playtime/PlaytimeNotifications";
import { SettingsNotifications } from "./features/settings/SettingsNotifications";
import "./App.css";

function App() {
  const [activeFeature, setActiveFeature] = useState<FeatureId>("home");
  const { t } = useTranslation();

  useEffect(() => {
    invoke("set_tray_menu_text", {
      show: t("settings.general.tray.show"),
      quit: t("settings.general.tray.quit"),
    }).catch((error: unknown) => {
      console.error("Failed to update tray menu language:", error);
    });
  }, [t]);

  return (
    <TooltipProvider>
      <SidebarProvider>
        <Sidebar
          activeFeature={activeFeature}
          onFeatureSelect={setActiveFeature}
        />

        <SidebarInset className="main-content">
          <PlaytimeNotifications />
          <SettingsNotifications />
          {featureRegistry.map((feature) => {
            const FeatureComponent = feature.component;

            return activeFeature === feature.id ? (
              <FeatureComponent key={feature.id} />
            ) : null;
          })}
        </SidebarInset>
      </SidebarProvider>
    </TooltipProvider>
  );
}

export default App;
