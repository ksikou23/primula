import assert from "node:assert/strict";
import test from "node:test";
import { requestThumbnail, setThumbnailPriority } from "../src/features/games/thumbnailRequests.ts";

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
