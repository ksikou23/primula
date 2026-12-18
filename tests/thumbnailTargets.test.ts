import assert from "node:assert/strict";
import test from "node:test";
import {
  estimateThumbnailCount,
  RunningThumbnailTargets,
  visibleThumbnailCount,
} from "../src/features/games/thumbnailTargets.ts";

test("retains at most five unconfirmed games, excluding list and confirmed games", () => {
  const running = new RunningThumbnailTargets();
  running.update(["a", "b", "c", "d", "e", "f", "g"], false);
  running.update(["g"], true);
  assert.deepEqual(running.targets(new Set(["a"])), new Set(["g", "f", "e", "d", "c", "b"]));
  assert.deepEqual(running.targets(new Set()), new Set(["g", "f", "e", "d", "c", "b"]));
  running.update(["a"], false);
  assert.deepEqual(running.targets(new Set()), new Set(["a"]));
});

test("measures initial viewport rows and one extra row", () => {
  const tops = [100, 100, 100, 400, 400, 400, 700, 700, 700, 1000, 1000, 1000];
  assert.equal(visibleThumbnailCount(tops, 750), 12);
  assert.equal(visibleThumbnailCount(tops, 700), 9);
  assert.equal(visibleThumbnailCount(tops, 50), 3);
  assert.equal(visibleThumbnailCount([], 750), 0);
});

test("estimates more than the visible image rows and rejects unavailable dimensions", () => {
  // 6, 3, 7, 8 and 7 columns, as the list has in windows of these sizes.
  assert.equal(estimateThumbnailCount(952, 800), 5 * 6);
  assert.equal(estimateThumbnailCount(472, 800), 5 * 3);
  assert.equal(estimateThumbnailCount(1592, 1040), 5 * 7);
  assert.equal(estimateThumbnailCount(2232, 1400), 6 * 8);
  assert.equal(estimateThumbnailCount(952, 600), 5 * 7);
  assert.equal(estimateThumbnailCount(1000, 1800), 8 * 5);
  assert.equal(estimateThumbnailCount(700, 1400), 9 * 5);
  assert.equal(estimateThumbnailCount(0, 800), null);
  assert.equal(estimateThumbnailCount(Number.NaN, 800), null);
});
