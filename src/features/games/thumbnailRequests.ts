import { invoke } from "@tauri-apps/api/core";
import type { ThumbnailSource } from "@/settings";

export type ThumbnailImage = {
  data: string;
  source: ThumbnailSource | null;
};

export type ThumbnailResult = {
  image: ThumbnailImage | null;
  failed: boolean;
  refreshAfterSeconds: number;
};

type Request = {
  users: number;
  promise: Promise<ThumbnailResult>;
};

const requests = new Map<string, Request>();
const priorityUpdates = new Map<string, Promise<void>>();

export function setThumbnailPriority(gameId: string, priority: 0 | 1 | 2) {
  const previous = priorityUpdates.get(gameId) ?? Promise.resolve();
  const update = previous.then(() => invoke<void>("set_thumbnail_priority", { gameId, priority }))
    .catch((error: unknown) => { console.error("Failed to update thumbnail priority:", error); });
  priorityUpdates.set(gameId, update);
  void update.then(() => {
    if (priorityUpdates.get(gameId) === update) priorityUpdates.delete(gameId);
  });
}

export function requestThumbnail(gameId: string, priority: string) {
  const key = JSON.stringify([gameId, priority]);
  let request = requests.get(key);
  if (!request) {
    const current: Request = {
      users: 0,
      promise: invoke<ThumbnailResult>("get_game_thumbnail", { gameId }),
    };
    request = current;
    requests.set(key, current);
    void current.promise.then(() => {
      if (requests.get(key) === current) requests.delete(key);
    }, () => {
      if (requests.get(key) === current) requests.delete(key);
    });
  }
  const current = request;
  current.users += 1;
  let released = false;
  return {
    promise: current.promise,
    release() {
      if (released) return;
      released = true;
      current.users -= 1;
      if (current.users === 0) {
        if (requests.get(key) === current) requests.delete(key);
      }
    },
  };
}
