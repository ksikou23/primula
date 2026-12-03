import assert from "node:assert/strict";
import test from "node:test";
import {
  beginThumbnailCacheRead,
  invalidateThumbnailCache,
  peekThumbnail,
  peekThumbnailLayout,
  prefetchThumbnails,
  rememberCachedThumbnail,
  rememberThumbnail,
  rememberThumbnailLayout,
  requestThumbnail,
  setThumbnailCachePriority,
  setThumbnailCacheTargets,
  setThumbnailPriority,
  thumbnailCacheDiskReadCurrent,
} from "../src/features/games/thumbnailRequests.ts";

const preparedImages: MockImage[] = [];
class MockImage {
  src = "";
  naturalWidth = 0;
  naturalHeight = 0;
  onload: (() => void) | null = null;

  constructor() {
    preparedImages.push(this);
  }
}
Object.assign(globalThis, { Image: MockImage });

test("thumbnail requests are shared without a frontend concurrency limit", async () => {
  const calls: string[] = [];
  const releases = new Map<string, () => void>();
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string, args: { gameId: string }) {
          assert.equal(command, "get_game_thumbnail");
          calls.push(args.gameId);
          await new Promise<void>((resolve) => releases.set(args.gameId, resolve));
          return { image: { data: args.gameId, source: "fanza" }, failed: false, refreshAfterSeconds: 600 };
        },
      },
    },
  });

  const one = requestThumbnail("one", "a,b");
  const shared = requestThumbnail("one", "a,b");
  const two = requestThumbnail("two", "a,b");
  const three = requestThumbnail("three", "a,b");
  const four = requestThumbnail("four", "a,b");
  const five = requestThumbnail("five", "a,b");
  assert.deepEqual(calls, ["one", "two", "three", "four", "five"]);
  one.release();
  releases.get("one")!();
  assert.deepEqual((await shared.promise)?.image, { data: "one", source: "fanza" });
  shared.release();
  releases.get("two")!();
  releases.get("three")!();
  releases.get("four")!();
  releases.get("five")!();
  await Promise.all([two.promise, three.promise, four.promise, five.promise]);
  two.release();
  three.release();
  four.release();
  five.release();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, ["one", "two", "three", "four", "five"]);
});

test("priority changes for a game are sent in order", async () => {
  const calls: number[] = [];
  const releases: (() => void)[] = [];
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string, args: { priority: number }) {
          assert.equal(command, "set_thumbnail_priority");
          calls.push(args.priority);
          await new Promise<void>((resolve) => releases.push(resolve));
        },
      },
    },
  });
  setThumbnailPriority("game", 1);
  setThumbnailPriority("game", 2);
  setThumbnailPriority("game", 0);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, [1]);
  releases[0]();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, [1, 2]);
  releases[1]();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, [1, 2, 0]);
  releases[2]();
});

test("a request with no remaining viewers is not reused after navigation", async () => {
  const releases: (() => void)[] = [];
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke() {
          const index = releases.length;
          await new Promise<void>((resolve) => releases.push(resolve));
          return { image: { data: String(index), source: "steam" }, failed: false, refreshAfterSeconds: 600 };
        },
      },
    },
  });
  const old = requestThumbnail("game", "a,b");
  old.release();
  const current = requestThumbnail("game", "a,b");
  assert.equal(releases.length, 2);
  releases[0]();
  releases[1]();
  assert.deepEqual((await old.promise)?.image, { data: "0", source: "steam" });
  assert.deepEqual((await current.promise)?.image, { data: "1", source: "steam" });
  current.release();
});

test("target removal and invalidation prevent stale results from being cached", () => {
  const priority = "cache-test";
  const result = { image: { data: "old", source: "steam" as const }, failed: false, refreshAfterSeconds: 600 };
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["cache-game"], []);
  const old = beginThumbnailCacheRead("cache-game");
  rememberThumbnail("cache-game", priority, old, result);
  assert.equal(peekThumbnail("cache-game", priority)?.data, "old");

  invalidateThumbnailCache(["cache-game"]);
  rememberThumbnail("cache-game", priority, old, result);
  assert.equal(peekThumbnail("cache-game", priority), null);
  const current = beginThumbnailCacheRead("cache-game");
  rememberThumbnail("cache-game", priority, current, { ...result, image: { ...result.image, data: "new" } });
  rememberThumbnail("cache-game", priority, old, result);
  assert.equal(peekThumbnail("cache-game", priority)?.data, "new");

  const earlier = beginThumbnailCacheRead("cache-game");
  const later = beginThumbnailCacheRead("cache-game");
  rememberThumbnail("cache-game", priority, later, { ...result, image: { ...result.image, data: "latest" } });
  rememberThumbnail("cache-game", priority, earlier, result);
  assert.equal(peekThumbnail("cache-game", priority)?.data, "latest");

  setThumbnailCacheTargets([], []);
  setThumbnailCacheTargets(["cache-game"], []);
  rememberThumbnail("cache-game", priority, current, result);
  assert.equal(peekThumbnail("cache-game", priority), null);
  setThumbnailCacheTargets([], []);
});

test("cached images are prepared and their layout survives matching cache updates", () => {
  const priority = "layout-test";
  const result = { image: { data: "wide", source: "steam" as const }, failed: false, refreshAfterSeconds: 600 };
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["layout-game"], []);
  rememberThumbnail("layout-game", priority, beginThumbnailCacheRead("layout-game"), result);
  const prepared = preparedImages.at(-1)!;
  assert.equal(prepared.src, "wide");
  assert.equal(peekThumbnailLayout("layout-game", priority, "wide"), undefined);
  prepared.naturalWidth = 300;
  prepared.naturalHeight = 100;
  prepared.onload!();
  assert.equal(peekThumbnailLayout("layout-game", priority, "wide"), true);

  rememberCachedThumbnail("layout-game", priority, beginThumbnailCacheRead("layout-game"), {
    ...result,
    needsRefresh: false,
  });
  assert.equal(preparedImages.at(-1), prepared);
  assert.equal(peekThumbnailLayout("layout-game", priority, "wide"), true);
  assert.equal(peekThumbnailLayout("layout-game", "other-priority", "wide"), undefined);
  setThumbnailCacheTargets([], []);
  assert.equal(peekThumbnailLayout("layout-game", priority, "wide"), undefined);
});

test("late layout results do not affect replacement or invalidated images", () => {
  const priority = "layout-race";
  const result = { image: { data: "old", source: "booth" as const }, failed: false, refreshAfterSeconds: 600 };
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["layout-race-game"], []);
  rememberThumbnail("layout-race-game", priority, beginThumbnailCacheRead("layout-race-game"), result);
  const old = preparedImages.at(-1)!;
  rememberThumbnail("layout-race-game", priority, beginThumbnailCacheRead("layout-race-game"), {
    ...result,
    image: { ...result.image, data: "new" },
  });
  const current = preparedImages.at(-1)!;
  old.naturalWidth = 300;
  old.naturalHeight = 100;
  old.onload!();
  rememberThumbnailLayout("layout-race-game", priority, "old", true);
  assert.equal(peekThumbnailLayout("layout-race-game", priority, "new"), undefined);
  rememberThumbnailLayout("layout-race-game", priority, "new", false);
  assert.equal(peekThumbnailLayout("layout-race-game", priority, "new"), false);
  invalidateThumbnailCache(["layout-race-game"]);
  current.onload!();
  assert.equal(peekThumbnailLayout("layout-race-game", priority, "new"), undefined);
  setThumbnailCacheTargets([], []);
});

test("prefetch ignores a disk result when its target was removed and added again", async () => {
  let finish: (value: unknown) => void = () => {};
  let calls = 0;
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        invoke(command: string) {
          assert.equal(command, "get_cached_game_thumbnail");
          calls++;
          if (calls === 1)
            return new Promise((resolve) => {
              finish = resolve;
            });
          return Promise.resolve({
            image: { data: "new", source: "steam" },
            failed: false,
            refreshAfterSeconds: 600,
            needsRefresh: false,
          });
        },
      },
    },
  });
  setThumbnailCachePriority("prefetch-test");
  setThumbnailCacheTargets(["prefetch-game"], []);
  prefetchThumbnails();
  setThumbnailCacheTargets([], []);
  setThumbnailCacheTargets(["prefetch-game"], []);
  prefetchThumbnails();
  await new Promise((resolve) => setImmediate(resolve));
  finish({ image: { data: "old", source: "steam" }, failed: false, refreshAfterSeconds: 600, needsRefresh: false });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(peekThumbnail("prefetch-game", "prefetch-test")?.data, "new");
  setThumbnailCacheTargets([], []);
});

test("a delayed disk read cannot replace a completed refresh", () => {
  const priority = "disk-race";
  const stale = {
    image: { data: "old", source: "steam" as const },
    failed: false,
    refreshAfterSeconds: 1,
    needsRefresh: true,
  };
  const fresh = { image: { data: "new", source: "steam" as const }, failed: false, refreshAfterSeconds: 600 };
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["disk-race-game"], []);
  const refresh = beginThumbnailCacheRead("disk-race-game");
  const disk = beginThumbnailCacheRead("disk-race-game");
  rememberThumbnail("disk-race-game", priority, refresh, fresh);
  assert.equal(thumbnailCacheDiskReadCurrent("disk-race-game", disk), false);
  rememberCachedThumbnail("disk-race-game", priority, disk, stale);
  assert.equal(peekThumbnail("disk-race-game", priority)?.data, "new");
  setThumbnailCacheTargets([], []);
});

test("a refresh replaces a disk result that completed while it was in flight", () => {
  const priority = "refresh-race";
  const stale = {
    image: { data: "old", source: "steam" as const },
    failed: false,
    refreshAfterSeconds: 1,
    needsRefresh: true,
  };
  const fresh = { image: { data: "new", source: "steam" as const }, failed: false, refreshAfterSeconds: 600 };
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["refresh-race-game"], []);
  const refresh = beginThumbnailCacheRead("refresh-race-game");
  const disk = beginThumbnailCacheRead("refresh-race-game");
  rememberCachedThumbnail("refresh-race-game", priority, disk, stale);
  assert.equal(peekThumbnail("refresh-race-game", priority)?.data, "old");
  rememberThumbnail("refresh-race-game", priority, refresh, fresh);
  assert.equal(peekThumbnail("refresh-race-game", priority)?.data, "new");
  setThumbnailCacheTargets([], []);
});

test("prefetch discards a delayed disk result after a refresh completes", async () => {
  let finish: (value: unknown) => void = () => {};
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        invoke(command: string) {
          assert.equal(command, "get_cached_game_thumbnail");
          return new Promise((resolve) => {
            finish = resolve;
          });
        },
      },
    },
  });
  const priority = "prefetch-race";
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["prefetch-race-game"], []);
  prefetchThumbnails();
  const refresh = beginThumbnailCacheRead("prefetch-race-game");
  rememberThumbnail("prefetch-race-game", priority, refresh, {
    image: { data: "new", source: "steam" },
    failed: false,
    refreshAfterSeconds: 600,
  });
  finish({ image: { data: "old", source: "steam" }, failed: false, refreshAfterSeconds: 1, needsRefresh: true });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(peekThumbnail("prefetch-race-game", priority)?.data, "new");
  setThumbnailCacheTargets([], []);
});

test("prefetch retries its disk read when another stale disk result was stored", async () => {
  let finish: (value: unknown) => void = () => {};
  let diskReads = 0;
  const stale = {
    image: { data: "old", source: "steam" as const },
    failed: false,
    refreshAfterSeconds: 1,
    needsRefresh: true,
  };
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        invoke(command: string) {
          if (command === "get_game_thumbnail") {
            return Promise.resolve({
              image: { data: "new", source: "steam" },
              failed: false,
              refreshAfterSeconds: 600,
            });
          }
          assert.equal(command, "get_cached_game_thumbnail");
          diskReads++;
          return diskReads === 1
            ? new Promise((resolve) => {
                finish = resolve;
              })
            : Promise.resolve(stale);
        },
      },
    },
  });
  const priority = "prefetch-retry";
  setThumbnailCachePriority(priority);
  setThumbnailCacheTargets(["prefetch-retry-game"], []);
  prefetchThumbnails();
  const otherDisk = beginThumbnailCacheRead("prefetch-retry-game");
  rememberCachedThumbnail("prefetch-retry-game", priority, otherDisk, stale);
  finish(stale);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(diskReads, 2);
  assert.equal(peekThumbnail("prefetch-retry-game", priority)?.data, "new");
  setThumbnailCacheTargets([], []);
});
