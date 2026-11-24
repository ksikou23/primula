import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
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
import { GameDetailFeature, type InitialGameDetails } from "./features/games/GameDetailFeature";
import { gameBrandFromSnapshot, type BrandSnapshot } from "./features/brands/brands";
import { useThumbnailCache } from "./features/games/useThumbnailCache";
import { useGameTitlesChanged } from "./features/games/useGameTitlesChanged";
import { ErogamescapeUpdateDialog } from "./features/settings/general/ErogamescapeUpdateDialog";
import {
  dismissOperationError, refreshErogamescapeUpdateStatus, useErogamescapeUpdate,
} from "./features/settings/general/erogamescapeUpdate";
import "./App.css";

type Screen =
  | { type: "feature"; feature: FeatureId }
  | { type: "gameDetail"; feature: FeatureId; gameId: string; initialGame?: InitialGameDetails; returnTo: Screen };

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
  const [selectedBrand, setSelectedBrand] = useState<string | null>(null);
  const { t } = useTranslation();
  const update = useErogamescapeUpdate();
  const titleChanges = useGameTitlesChanged();
  const [brandPrefetch, setBrandPrefetch] = useState<{
    screen: Screen; titleRevision: number; generation: number; status: typeof update.update.status; snapshot: BrandSnapshot;
  } | null>(null);
  useThumbnailCache(screen.type === "feature" &&
    (screen.feature === "games" || (screen.feature === "brands" && selectedBrand !== null)));

  useEffect(() => {
    if (screen.type !== "feature" || !["home", "games"].includes(screen.feature) || !titleChanges.initialized) return;
    let active = true;
    invoke<BrandSnapshot>("get_brands").then((snapshot) => {
      if (active) setBrandPrefetch({
        screen, titleRevision: titleChanges.revision,
        generation: update.update.generation, status: update.update.status, snapshot,
      });
    }).catch((error: unknown) => {
      if (active) console.error("Failed to prefetch game brands:", error);
    });
    return () => { active = false; };
  }, [screen, titleChanges.initialized, titleChanges.revision, update.update.generation, update.update.status]);

  useEffect(() => {
    if (update.ready && !update.starting && update.update.status !== "running") return;
    void refreshErogamescapeUpdateStatus();
    const timer = window.setInterval(() => void refreshErogamescapeUpdateStatus(), 1000);
    return () => window.clearInterval(timer);
  }, [update.ready, update.starting, update.update.status]);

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
          {update.operationError && <div role="alert" className="flex items-center justify-between gap-4 px-4 pt-4 text-sm text-destructive">
            <span>{t("erogamescape.pendingOperationError")}</span>
            <Button type="button" variant="outline" size="sm" onClick={dismissOperationError}>{t("common.close")}</Button>
          </div>}
          {screen.type === "gameDetail" ? (
            <GameDetailFeature
              key={screen.gameId}
              gameId={screen.gameId}
              initialGame={screen.initialGame}
              backLabel={t("history.backTo", { destination: t(featureLabelKey(screen.returnTo.feature)) })}
              onBack={() => {
                setBrandPrefetch(null);
                setScreen(screen.returnTo);
              }}
              onOpenBrand={(key) => {
                setSelectedBrand(key);
                setScreen({ type: "feature", feature: "brands" });
              }}
            />
          ) : featureRegistry.map((feature) => {
            const FeatureComponent = feature.component;

            const props = {
              selectedBrand,
              onSelectBrand: setSelectedBrand,
              onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => {
                const prefetched = brandPrefetch?.screen === screen &&
                  brandPrefetch.titleRevision === titleChanges.revision &&
                  brandPrefetch.generation === update.update.generation &&
                  brandPrefetch.status === update.update.status ? brandPrefetch.snapshot : null;
                setScreen({
                  type: "gameDetail",
                  feature: screen.feature,
                  gameId,
                  initialGame: initialGame && {
                    ...initialGame,
                    initialBrand: initialGame.initialBrand ?? (prefetched ? gameBrandFromSnapshot(prefetched, gameId) : undefined),
                  },
                  returnTo: screen,
                });
              },
            };
            return screen.feature === feature.id ? (
              <FeatureComponent key={feature.id === "games" || feature.id === "review"
                ? `${feature.id}-${refreshVersions[feature.id]}`
                : feature.id} {...props} />
            ) : null;
          })}
        </SidebarInset>
      </SidebarProvider>
      <ErogamescapeUpdateDialog />
    </TooltipProvider>
  );
}

export default App;
