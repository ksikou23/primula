import { useEffect, useLayoutEffect } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { useSettingsSnapshot } from "@/settings";
import { useGameData } from "@/gameData";
import { sortGames } from "./gameSorting";
import { recentGames } from "./recentGames";
import { useRunningGamesSnapshot } from "./runningGames";
import {
  invalidateThumbnailCache,
  prefetchThumbnails,
  setThumbnailCachePriority,
  setThumbnailCacheTargets,
} from "./thumbnailRequests";
import { estimateThumbnailCount, RunningThumbnailTargets } from "./thumbnailTargets";

const running = new RunningThumbnailTargets();
let listTargets = new Set<string>();
// The home screen's recently played games stay targets on every screen, so that their covers show at once on return.
let recentTargets = new Set<string>();

function updateTargets() {
  const targets = new Set([...listTargets, ...recentTargets]);
  setThumbnailCacheTargets(targets, running.targets(targets));
  prefetchThumbnails();
}

export function setVisibleThumbnailTargets(gameIds: Iterable<string>) {
  listTargets = new Set(gameIds);
  updateTargets();
}

export function useThumbnailCache(listVisible: boolean) {
  const { values } = useSettingsSnapshot();
  const { i18n } = useTranslation();
  const { data } = useGameData();
  const runningSnapshot = useRunningGamesSnapshot();
  const priority = values.thumbnailPriority.join(",");
  const locale = i18n.resolvedLanguage ?? i18n.language;

  useLayoutEffect(() => {
    setThumbnailCachePriority(priority);
    prefetchThumbnails();
  }, [priority]);

  useEffect(() => {
    if (runningSnapshot.status !== "loaded") return;
    running.update(new Set(runningSnapshot.result.games.map((game) => game.gameId)), runningSnapshot.result.incomplete);
    updateTargets();
  }, [runningSnapshot]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let failed = false;

    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          invalidateThumbnailCache(payload);
          prefetchThumbnails();
        });
        if (cancelled) {
          void Promise.resolve()
            .then(stop)
            .catch((error: unknown) => {
              console.error("Failed to unsubscribe from thumbnail cache updates:", error);
            });
          return;
        }
        unlisten = stop;
        if (failed) {
          invalidateThumbnailCache();
          prefetchThumbnails();
        }
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to thumbnail cache updates:", error);
        failed = true;
        retry = setTimeout(() => void connect(), 10_000);
      }
    }

    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) clearTimeout(retry);
      if (unlisten) {
        const stop = unlisten;
        void Promise.resolve()
          .then(stop)
          .catch((error: unknown) => {
            console.error("Failed to unsubscribe from thumbnail cache updates:", error);
          });
      }
    };
  }, []);

  useLayoutEffect(() => {
    recentTargets = new Set(data ? recentGames(data.games, runningSnapshot).map((game) => game.gameId) : []);
    updateTargets();
  }, [data, runningSnapshot]);

  useLayoutEffect(() => {
    if (listVisible) return;
    const games = data
      ? sortGames(
          data.games,
          values.gameSort,
          locale,
          values.gameSortReversed,
          i18n.getFixedT(locale)("games.unknownTitle"),
        )
      : undefined;

    function updateEstimate() {
      if (!games) return;
      if (games.length === 0) {
        setVisibleThumbnailTargets([]);
        return;
      }
      const main = document.querySelector<HTMLElement>(".main-content");
      if (!main) return;
      const style = window.getComputedStyle(main);
      const width = main.getBoundingClientRect().width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      const count = estimateThumbnailCount(width, window.innerHeight);
      if (count === null) return;
      setVisibleThumbnailTargets(games.slice(0, count).map((game) => game.gameId));
    }

    updateEstimate();
    window.addEventListener("resize", updateEstimate);
    return () => {
      window.removeEventListener("resize", updateEstimate);
    };
  }, [data, listVisible, values.gameSort, values.gameSortReversed, locale, i18n]);
}
