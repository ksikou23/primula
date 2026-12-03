import { Channel, invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { invalidateThumbnailCache, prefetchThumbnails } from "./thumbnailRequests";

type Progress = {
  completed: number;
  total: number;
  failed: number;
};

type Snapshot = {
  refreshing: boolean;
  progress: Progress | null;
  result: "complete" | "error" | null;
};

let snapshot: Snapshot = { refreshing: false, progress: null, result: null };
let operation: Promise<void> | null = null;
const listeners = new Set<() => void>();

function setSnapshot(next: Snapshot) {
  snapshot = next;
  for (const listener of listeners) listener();
}

export function useThumbnailRefreshSnapshot() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    () => snapshot,
  );
}

export function refreshAllThumbnails(): Promise<void> {
  if (operation) return operation;

  setSnapshot({ refreshing: true, progress: null, result: null });
  operation = (async () => {
    try {
      let active = true;
      const onProgress = new Channel<Progress>((progress) => {
        if (active) setSnapshot({ refreshing: true, progress, result: null });
      });
      let result: Progress;
      try {
        result = await invoke<Progress>("refresh_all_game_thumbnails", { onProgress });
      } finally {
        active = false;
      }
      invalidateThumbnailCache();
      prefetchThumbnails();
      setSnapshot({ refreshing: false, progress: result, result: "complete" });
    } catch (error) {
      console.error("Failed to refresh all game thumbnails:", error);
      setSnapshot({ refreshing: false, progress: snapshot.progress, result: "error" });
    } finally {
      operation = null;
    }
  })();
  return operation;
}
