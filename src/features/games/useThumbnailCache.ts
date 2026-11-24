import { useEffect, useLayoutEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { useSettingsSnapshot } from "@/settings";
import { sortGames, type SortableGame } from "./gameSorting";
import { updateRetainedRunningGames, watchRunningGames } from "./runningGames";
import {
  invalidateThumbnailCache, prefetchThumbnails, setThumbnailCachePriority, setThumbnailCacheTargets,
} from "./thumbnailRequests";
import { estimateThumbnailCount, RunningThumbnailTargets } from "./thumbnailTargets";

const running = new RunningThumbnailTargets();
let listTargets = new Set<string>();

function updateTargets() {
  setThumbnailCacheTargets(listTargets, running.targets(listTargets));
  prefetchThumbnails();
}

export function setVisibleThumbnailTargets(gameIds: Iterable<string>) {
  listTargets = new Set(gameIds);
  updateTargets();
}

export function useThumbnailCache(listVisible: boolean) {
  const { values } = useSettingsSnapshot();
  const { i18n } = useTranslation();
  const priority = values.thumbnailPriority.join(",");
  const locale = i18n.resolvedLanguage ?? i18n.language;

  useLayoutEffect(() => {
    setThumbnailCachePriority(priority);
    prefetchThumbnails();
  }, [priority]);

  useEffect(() => watchRunningGames(() => {}, (ids, incomplete, uncertainIds) => {
    updateRetainedRunningGames(ids, uncertainIds);
    running.update(ids, incomplete);
    updateTargets();
  }), []);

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
          void Promise.resolve().then(stop).catch((error: unknown) => {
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
        void Promise.resolve().then(stop).catch((error: unknown) => {
          console.error("Failed to unsubscribe from thumbnail cache updates:", error);
        });
      }
    };
  }, []);

  useLayoutEffect(() => {
    if (listVisible) return;
    let cancelled = false;
    let requestId = 0;
    let games: SortableGame[] | undefined;

    function updateEstimate() {
      if (!games) return;
      if (games.length === 0) {
        setVisibleThumbnailTargets([]);
        return;
      }
      const main = document.querySelector<HTMLElement>(".main-content");
      if (!main) return;
      const style = window.getComputedStyle(main);
      const width = main.getBoundingClientRect().width
        - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      const count = estimateThumbnailCount(width, window.innerHeight, window.innerWidth);
      if (count === null) return;
      setVisibleThumbnailTargets(games.slice(0, count).map((game) => game.gameId));
    }

    function refresh() {
      const current = ++requestId;
      invoke<SortableGame[]>("list_games").then((result) => {
        if (cancelled || current !== requestId) return;
        games = sortGames(result, values.gameSort, locale, values.gameSortReversed, i18n.getFixedT(locale)("games.unknownTitle"));
        updateEstimate();
      }).catch((error: unknown) => {
        if (!cancelled && current === requestId && error !== "unsupported_platform") {
          console.error("Failed to retrieve games for thumbnail cache:", error);
        }
      });
    }

    refresh();
    const timer = window.setInterval(refresh, 60_000);
    window.addEventListener("resize", updateEstimate);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener("resize", updateEstimate);
    };
  }, [listVisible, values.gameSort, values.gameSortReversed, locale, i18n]);
}
