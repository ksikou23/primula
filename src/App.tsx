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
import { AudioNotifications } from "./features/audio/AudioNotifications";
import { SettingsNotifications } from "./features/settings/SettingsNotifications";
import { GameDetailFeature } from "./features/games/GameDetailFeature";
import { useThumbnailCache } from "./features/games/useThumbnailCache";
import "./App.css";

type Screen =
  | { type: "feature"; feature: FeatureId }
  | { type: "gameDetail"; feature: FeatureId; gameId: string; returnTo: Screen };

function featureLabelKey(id: FeatureId) {
  const feature = featureRegistry.find((item) => item.id === id);
  if (!feature) {
    throw new Error(`Unknown feature: ${id}`);
  }
  return feature.labelKey;
}

function App() {
  const [screen, setScreen] = useState<Screen>({ type: "feature", feature: "home" });
  const [refreshVersions, setRefreshVersions] = useState({ games: 0, review: 0 });
  const { t } = useTranslation();
  useThumbnailCache(screen.type === "feature" && screen.feature === "games");

  function selectFeature(feature: FeatureId) {
    if (screen.feature === feature && (feature === "games" || feature === "review")) {
      window.scrollTo({ top: 0, left: 0, behavior: "instant" });
      setRefreshVersions((current) => ({ ...current, [feature]: current[feature] + 1 }));
    }
    setScreen({ type: "feature", feature });
  }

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
          activeFeature={screen.feature}
          onFeatureSelect={selectFeature}
        />

        <SidebarInset className="main-content">
          <PlaytimeNotifications />
          <AudioNotifications />
          <SettingsNotifications />
          {screen.type === "gameDetail" ? (
            <GameDetailFeature
              key={screen.gameId}
              gameId={screen.gameId}
              backLabel={t("history.backTo", { destination: t(featureLabelKey(screen.returnTo.feature)) })}
              onBack={() => setScreen(screen.returnTo)}
            />
          ) : featureRegistry.map((feature) => {
            const FeatureComponent = feature.component;

            return screen.feature === feature.id ? (
              <FeatureComponent key={feature.id === "games" || feature.id === "review"
                ? `${feature.id}-${refreshVersions[feature.id]}`
                : feature.id} onOpenGame={(gameId) => setScreen({
                type: "gameDetail",
                feature: screen.feature,
                gameId,
                returnTo: screen,
              })} />
            ) : null;
          })}
        </SidebarInset>
      </SidebarProvider>
    </TooltipProvider>
  );
}

export default App;
