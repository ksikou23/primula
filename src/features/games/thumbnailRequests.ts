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
  gameId: string;
  users: number;
  promise: Promise<ThumbnailResult>;
};

type CacheEntry = {
  image: ThumbnailImage | null;
  priority: string;
  expiresAt: number;
  refreshSequence: number;
  prepared?: { element: HTMLImageElement; wide?: boolean };
};

export type ThumbnailCacheRead = {
  token: object | undefined;
  sequence: number;
  entry: object | undefined;
};

const targets = { gamesList: new Set<string>(), runningGames: new Set<string>() };
const tokens = new Map<string, object>();
const thumbnails = new Map<string, CacheEntry>();
const prefetching = new Map<string, object>();
const retryAfter = new Map<string, number>();
let sequence = 0;
let cachePriority = "";
const requests = new Map<string, Request>();
const priorityUpdates = new Map<string, Promise<void>>();

function forgetRequests(gameId: string) {
  for (const [key, request] of requests) {
    if (request.gameId === gameId) requests.delete(key);
  }
}

function resetTarget(gameId: string) {
  thumbnails.delete(gameId);
  retryAfter.delete(gameId);
  prefetching.delete(gameId);
  forgetRequests(gameId);
  if (tokens.has(gameId)) tokens.set(gameId, {});
}

export function setThumbnailCachePriority(priority: string) {
  if (cachePriority === priority) return;
  cachePriority = priority;
  for (const gameId of tokens.keys()) resetTarget(gameId);
}

export function setThumbnailCacheTargets(gamesList: Iterable<string>, runningGames: Iterable<string>) {
  targets.gamesList = new Set(gamesList);
  targets.runningGames = new Set(runningGames);
  const next = new Set([...targets.gamesList, ...targets.runningGames]);
  for (const gameId of tokens.keys()) {
    if (!next.has(gameId)) {
      resetTarget(gameId);
      tokens.delete(gameId);
    }
  }
  for (const gameId of next) {
    if (!tokens.has(gameId)) tokens.set(gameId, {});
  }
}

export function invalidateThumbnailCache(gameIds?: Iterable<string>) {
  for (const gameId of gameIds ?? tokens.keys()) resetTarget(gameId);
}

export function beginThumbnailCacheRead(gameId: string): ThumbnailCacheRead {
  return { token: tokens.get(gameId), sequence: ++sequence, entry: thumbnails.get(gameId) };
}

export function thumbnailCacheReadCurrent(gameId: string, read: ThumbnailCacheRead): boolean {
  return tokens.get(gameId) === read.token && (thumbnails.get(gameId)?.refreshSequence ?? 0) <= read.sequence;
}

export function thumbnailCacheDiskReadCurrent(gameId: string, read: ThumbnailCacheRead): boolean {
  return thumbnailCacheReadCurrent(gameId, read) && thumbnails.get(gameId) === read.entry;
}

function prepareThumbnail(image: ThumbnailImage | null, previous: CacheEntry | undefined): CacheEntry["prepared"] {
  if (!image || image.source === "fanza" || image.source === "exe") return undefined;
  if (previous?.image?.data === image.data && previous.prepared) return previous.prepared;
  const element = new Image();
  const prepared: NonNullable<CacheEntry["prepared"]> = { element };
  element.onload = () => {
    prepared.wide = element.naturalWidth >= element.naturalHeight;
  };
  element.src = image.data;
  return prepared;
}

export function rememberThumbnail(gameId: string, priority: string, read: ThumbnailCacheRead, result: ThumbnailResult) {
  if (!read.token || !thumbnailCacheReadCurrent(gameId, read) || priority !== cachePriority) return;
  thumbnails.set(gameId, {
    image: result.image,
    priority,
    expiresAt: Date.now() + result.refreshAfterSeconds * 1000,
    refreshSequence: read.sequence,
    prepared: prepareThumbnail(result.image, thumbnails.get(gameId)),
  });
}

export function rememberCachedThumbnail(
  gameId: string,
  priority: string,
  read: ThumbnailCacheRead,
  result: ThumbnailResult & { needsRefresh: boolean },
) {
  if (!read.token || !thumbnailCacheDiskReadCurrent(gameId, read) || priority !== cachePriority) return;
  thumbnails.set(gameId, {
    image: result.image,
    priority,
    expiresAt: result.needsRefresh ? 0 : Date.now() + result.refreshAfterSeconds * 1000,
    refreshSequence: thumbnails.get(gameId)?.refreshSequence ?? 0,
    prepared: prepareThumbnail(result.image, thumbnails.get(gameId)),
  });
}

export function peekThumbnail(gameId: string, priority: string): ThumbnailImage | null {
  const cached = thumbnails.get(gameId);
  return cached?.priority === priority ? cached.image : null;
}

export function peekThumbnailLayout(gameId: string, priority: string, data: string): boolean | undefined {
  const cached = thumbnails.get(gameId);
  return cached?.priority === priority && cached.image?.data === data ? cached.prepared?.wide : undefined;
}

export function rememberThumbnailLayout(gameId: string, priority: string, data: string, wide: boolean) {
  const cached = thumbnails.get(gameId);
  if (cached?.priority === priority && cached.image?.data === data && cached.prepared) {
    cached.prepared.wide = wide;
  }
}

export function prefetchThumbnails() {
  for (const [gameId, token] of tokens) {
    const cached = thumbnails.get(gameId);
    if (cached && cached.expiresAt > Date.now()) continue;
    if (prefetching.has(gameId) || (retryAfter.get(gameId) ?? 0) > Date.now()) continue;
    prefetching.set(gameId, token);
    const priority = cachePriority;
    void (async () => {
      try {
        while (tokens.get(gameId) === token && cachePriority === priority) {
          const read = beginThumbnailCacheRead(gameId);
          let cached: (ThumbnailResult & { needsRefresh: boolean }) | null = null;
          try {
            cached = await invoke<(ThumbnailResult & { needsRefresh: boolean }) | null>("get_cached_game_thumbnail", {
              gameId,
            });
          } catch (error) {
            console.error("Failed to load cached thumbnail for prefetch:", error);
          }
          if (tokens.get(gameId) !== token || cachePriority !== priority) return;
          if (!thumbnailCacheDiskReadCurrent(gameId, read)) {
            const current = thumbnails.get(gameId);
            if (current && current.expiresAt > Date.now()) return;
            continue;
          }
          if (cached) {
            rememberCachedThumbnail(gameId, priority, read, cached);
            if (!cached.needsRefresh) return;
          }
          const nextRead = beginThumbnailCacheRead(gameId);
          const request = requestThumbnail(gameId, priority);
          try {
            const result = await request.promise;
            rememberThumbnail(gameId, priority, nextRead, result);
          } finally {
            request.release();
          }
          return;
        }
      } catch (error) {
        if (tokens.get(gameId) === token && cachePriority === priority) {
          console.error("Failed to prefetch thumbnail:", error);
          retryAfter.set(gameId, Date.now() + 10 * 60 * 1000);
        }
      } finally {
        if (prefetching.get(gameId) === token) prefetching.delete(gameId);
      }
    })();
  }
}

export function setThumbnailPriority(gameId: string, priority: 0 | 1 | 2) {
  const previous = priorityUpdates.get(gameId) ?? Promise.resolve();
  const update = previous
    .then(() => invoke<void>("set_thumbnail_priority", { gameId, priority }))
    .catch((error: unknown) => {
      console.error("Failed to update thumbnail priority:", error);
    });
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
      gameId,
      users: 0,
      promise: invoke<ThumbnailResult>("get_game_thumbnail", { gameId }),
    };
    request = current;
    requests.set(key, current);
    void current.promise.then(
      () => {
        if (requests.get(key) === current) requests.delete(key);
      },
      () => {
        if (requests.get(key) === current) requests.delete(key);
      },
    );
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
