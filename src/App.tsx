import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { SidebarInset, SidebarProvider } from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar } from "./components/Sidebar";
import { featureRegistry, type FeatureId } from "./features/featureRegistry";
import type { ReviewPeriod } from "./features/playtime/period";
import { PlaytimeNotifications } from "./features/playtime/PlaytimeNotifications";
import { AudioNotifications } from "./features/audio/AudioNotifications";
import { SettingsNotifications } from "./features/settings/SettingsNotifications";
import { RemoteStartupNotification } from "./features/settings/remote/RemoteStartupNotification";
import { SandboxieNotifications } from "./features/games/SandboxieNotifications";
import { ScreenshotNotifications } from "./features/screenshots/ScreenshotNotifications";
import { BoxOperationNotice } from "./features/games/BoxOperationNotice";
import { BoxSyncDialog } from "./features/games/BoxSyncDialog";
import { ShortcutLaunches } from "./features/games/ShortcutLaunches";
import { FirstVersionDialog } from "./features/games/FirstVersionDialog";
import { GameDetailFeature, type InitialGameDetails } from "./features/games/GameDetailFeature";
import { PeerGameDetailFeature } from "./features/games/PeerGameDetailFeature";
import type { PeerGame } from "./features/games/peerGames";
import { GameFileRegistration } from "./features/games/GameFileRegistration";
import type { SettingsTab } from "./features/settings/SettingsFeature";
import { SearchBar } from "./features/search/SearchBar";
import type { ArchiveGroup } from "./features/archive/ArchiveFeature";
import { useGameData, reloadGameData } from "./gameData";
import { useThumbnailCache } from "./features/games/useThumbnailCache";
import { ErogamescapeUpdateDialog } from "./features/settings/general/ErogamescapeUpdateDialog";
import {
  dismissOperationError,
  dismissUpdateError,
  dismissVndbLinkNotice,
  refreshErogamescapeUpdateStatus,
  useErogamescapeUpdate,
} from "./features/settings/general/erogamescapeUpdate";
import "./App.css";

type GameDetailScreen = {
  type: "gameDetail";
  feature: FeatureId;
  gameId: string;
  initialGame?: InitialGameDetails;
  returnTo: Screen;
  returnScrollY?: number;
};
type Screen =
  | {
      type: "feature";
      feature: FeatureId;
      /** The game whose box versions the archive shows. */
      archiveGame?: string | null;
      /** The game whose screenshots the screenshots page shows. */
      screenshotGame?: string | null;
      /** The details the archive was opened from, which opening them there goes back to. */
      openedFrom?: GameDetailScreen;
      /** The tab the settings open with, rather than the first. */
      settingsTab?: SettingsTab;
    }
  | GameDetailScreen
  | {
      type: "peerGameDetail";
      feature: FeatureId;
      game: PeerGame;
      returnTo: Screen;
      returnScrollY?: number;
    };

function featureLabelKey(id: FeatureId) {
  const feature = featureRegistry.find((item) => item.id === id);
  if (!feature) {
    throw new Error(`Unknown feature: ${id}`);
  }
  return feature.labelKey;
}

/** The position to return to after a game opened from the screen is closed; the home screen does not keep it. */
function scrollYToRestore(screen: Screen) {
  if (screen.feature === "archive") return 0;
  return screen.type === "feature" &&
    (screen.feature === "games" || screen.feature === "brands" || screen.feature === "review")
    ? window.scrollY
    : undefined;
}

function App() {
  const [screen, setScreen] = useState<Screen>({ type: "feature", feature: "home" });
  const pendingScrollY = useRef<number | null>(null);
  const brandListScrollY = useRef<number | null>(null);
  const archiveListScrollY = useRef(0);
  const screenshotListScrollY = useRef(0);
  const [refreshVersions, setRefreshVersions] = useState({ games: 0, review: 0 });
  const [selectedBrand, setSelectedBrand] = useState<string | null>(null);
  const [archiveGroup, setArchiveGroup] = useState<ArchiveGroup | null>(null);
  const [reviewPeriod, setReviewPeriod] = useState<ReviewPeriod | null>(null);
  const { t } = useTranslation();
  const update = useErogamescapeUpdate();
  const gameData = useGameData();
  useThumbnailCache(screen.type === "feature" && (screen.feature === "games" || screen.feature === "brands"));

  useLayoutEffect(() => {
    if (pendingScrollY.current === null) return;
    window.scrollTo({ top: pendingScrollY.current, left: 0, behavior: "instant" });
    pendingScrollY.current = null;
  }, [screen, selectedBrand]);

  useEffect(() => {
    if (update.ready && !update.starting && update.update.status !== "running" && update.pending === 0) return;
    void refreshErogamescapeUpdateStatus();
    const timer = window.setInterval(() => void refreshErogamescapeUpdateStatus(), 1000);
    return () => window.clearInterval(timer);
  }, [update.ready, update.starting, update.update.status, update.pending]);

  function selectFeature(feature: FeatureId) {
    if (feature !== "home" && feature !== "review") pendingScrollY.current = 0;
    if (feature === "brands") {
      brandListScrollY.current = null;
      setSelectedBrand(null);
    }
    if (feature === "archive") {
      archiveListScrollY.current = 0;
      setArchiveGroup(null);
    }
    if (feature === "review") setReviewPeriod(null);
    if (screen.feature === feature && (feature === "games" || feature === "review")) {
      if (feature === "review") window.scrollTo({ top: 0, left: 0, behavior: "instant" });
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
    invoke("set_remote_notification_text", { connected: t("remoteAdmin.connectionNotification") }).catch(
      (error: unknown) => {
        console.error("Failed to update remote notification language:", error);
      },
    );
    invoke("set_detection_notification_text", { text: t("home.provisional.notification") }).catch((error: unknown) => {
      console.error("Failed to update detection notification language:", error);
    });
  }, [t]);

  function openPeerGame(game: PeerGame) {
    const returnScrollY = scrollYToRestore(screen);
    pendingScrollY.current = 0;
    setScreen({ type: "peerGameDetail", feature: screen.feature, game, returnTo: screen, returnScrollY });
  }

  return (
    <TooltipProvider>
      <SidebarProvider>
        <Sidebar activeFeature={screen.feature} onFeatureSelect={selectFeature} />

        <SidebarInset className="main-content">
          <SearchBar
            data={gameData.data}
            dataError={!gameData.data && Boolean(gameData.error)}
            onOpenGame={(game) =>
              setScreen({
                type: "gameDetail",
                feature: screen.feature,
                gameId: game.gameId,
                initialGame: {
                  title: game.title,
                  executablePath: game.executablePath,
                  linkedId: game.linkedId,
                },
                returnTo: screen,
                returnScrollY: scrollYToRestore(screen),
              })
            }
            onOpenBrand={(key) => {
              if (screen.feature !== "brands") brandListScrollY.current = null;
              else if (selectedBrand === null) brandListScrollY.current = window.scrollY;
              pendingScrollY.current = 0;
              setSelectedBrand(key);
              setScreen({ type: "feature", feature: "brands" });
            }}
            onOpenPeerGame={openPeerGame}
            onOpenArchivedGame={(gameId) => {
              pendingScrollY.current = 0;
              archiveListScrollY.current = 0;
              setArchiveGroup("archived");
              setScreen({ type: "feature", feature: "archive", archiveGame: gameId });
            }}
          />
          {/* Hidden while no notice shows, so it adds no space then. */}
          <div className="mx-auto mb-6 w-full max-w-3xl empty:hidden">
            <PlaytimeNotifications />
            <AudioNotifications />
            <SettingsNotifications />
            <RemoteStartupNotification />
            <SandboxieNotifications />
            <ScreenshotNotifications />
            <BoxOperationNotice />
            <BoxSyncDialog />
            <ShortcutLaunches />
            <FirstVersionDialog />
            {(Boolean(gameData.error) || gameData.notificationError) && (
              <div role="alert" className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive">
                <span>{t(gameData.notificationError ? "history.autoUpdateError" : "common.databaseLoadError")}</span>
                <Button type="button" variant="outline" size="sm" onClick={() => void reloadGameData()}>
                  {t("audio.retry")}
                </Button>
              </div>
            )}
            {update.operationError && (
              <div role="alert" className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive">
                <span>{t("erogamescape.pendingOperationError")}</span>
                <Button type="button" variant="outline" size="sm" onClick={dismissOperationError}>
                  {t("common.close")}
                </Button>
              </div>
            )}
            {update.vndbLinkNotice && (
              <div role="alert" className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive">
                <span>{t(`erogamescape.vndbLink.${update.vndbLinkNotice}`)}</span>
                <Button type="button" variant="outline" size="sm" onClick={dismissVndbLinkNotice}>
                  {t("common.close")}
                </Button>
              </div>
            )}
            {update.updateError && (
              <div role="alert" className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive">
                <span>{t("erogamescape.updateStatus.failed")}</span>
                <Button type="button" variant="outline" size="sm" onClick={dismissUpdateError}>
                  {t("common.close")}
                </Button>
              </div>
            )}
          </div>
          {screen.type === "gameDetail" ? (
            <GameDetailFeature
              key={screen.gameId}
              gameId={screen.gameId}
              initialGame={screen.initialGame}
              backLabel={t("history.backTo", { destination: t(featureLabelKey(screen.returnTo.feature)) })}
              onBack={() => {
                if (screen.returnScrollY !== undefined) pendingScrollY.current = screen.returnScrollY;
                setScreen(screen.returnTo);
              }}
              onOpenBrand={(key) => {
                if (screen.feature !== "brands") brandListScrollY.current = null;
                setSelectedBrand(key);
                setScreen({ type: "feature", feature: "brands" });
              }}
              onOpenSnapshots={() => {
                pendingScrollY.current = 0;
                const { returnTo, gameId } = screen;
                // Going back and forth between the two does not pile up screens to go back through.
                const cameFromThere = returnTo.type === "feature" && returnTo.archiveGame === gameId;
                setScreen(
                  cameFromThere
                    ? returnTo
                    : { type: "feature", feature: "archive", archiveGame: gameId, openedFrom: screen },
                );
              }}
            />
          ) : screen.type === "peerGameDetail" ? (
            <PeerGameDetailFeature
              key={screen.game.gameId}
              initialGame={screen.game}
              backLabel={t("history.backTo", { destination: t(featureLabelKey(screen.returnTo.feature)) })}
              onBack={() => {
                if (screen.returnScrollY !== undefined) pendingScrollY.current = screen.returnScrollY;
                setScreen(screen.returnTo);
              }}
            />
          ) : (
            featureRegistry.map((feature) => {
              const FeatureComponent = feature.component;

              const props = {
                selectedBrand,
                reviewPeriod,
                archiveGroup,
                onSelectArchiveGroup: setArchiveGroup,
                settingsTab: screen.settingsTab,
                onOpenLaunchSettings: () => {
                  pendingScrollY.current = 0;
                  setScreen({ type: "feature", feature: "settings", settingsTab: "gameLaunch" });
                },
                archiveGame: screen.archiveGame ?? null,
                onSelectArchiveGame: (gameId: string | null) => {
                  if (gameId !== null) archiveListScrollY.current = window.scrollY;
                  pendingScrollY.current = gameId === null ? archiveListScrollY.current : 0;
                  setScreen({ ...screen, archiveGame: gameId });
                },
                screenshotGame: screen.screenshotGame ?? null,
                onSelectScreenshotGame: (gameId: string | null) => {
                  if (gameId !== null) screenshotListScrollY.current = window.scrollY;
                  pendingScrollY.current = gameId === null ? screenshotListScrollY.current : 0;
                  setScreen({ ...screen, screenshotGame: gameId });
                },
                onReviewPeriodChange: setReviewPeriod,
                onSelectBrand: (key: string | null) => {
                  if (selectedBrand === null && key !== null) brandListScrollY.current = window.scrollY;
                  if (selectedBrand !== null && key === null) pendingScrollY.current = brandListScrollY.current ?? 0;
                  setSelectedBrand(key);
                },
                onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => {
                  if (screen.feature === "review" || screen.feature === "archive") pendingScrollY.current = 0;
                  if (screen.openedFrom?.gameId === gameId) {
                    setScreen(screen.openedFrom);
                    return;
                  }
                  setScreen({
                    type: "gameDetail",
                    feature: screen.feature,
                    gameId,
                    initialGame,
                    returnTo: screen,
                    returnScrollY: scrollYToRestore(screen),
                  });
                },
                onOpenPeerGame: openPeerGame,
              };
              return screen.feature === feature.id ? (
                <FeatureComponent
                  key={
                    feature.id === "games" || feature.id === "review"
                      ? `${feature.id}-${refreshVersions[feature.id]}`
                      : feature.id
                  }
                  {...props}
                />
              ) : null;
            })
          )}
        </SidebarInset>
      </SidebarProvider>
      <ErogamescapeUpdateDialog />
      <GameFileRegistration />
    </TooltipProvider>
  );
}

export default App;
