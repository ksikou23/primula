import assert from "node:assert/strict";
import test from "node:test";
import { layoutSnapshotGraph } from "../src/features/games/snapshotGraph.ts";

test("keeps a line of snapshots in one lane", () => {
  const rows = layoutSnapshotGraph([
    { id: "c", parent: "b" },
    { id: "b", parent: "a" },
    { id: "a", parent: null },
  ]);
  assert.deepEqual(rows, [
    { column: 0, above: [], below: ["b"] },
    { column: 0, above: ["b"], below: ["a"] },
    { column: 0, above: ["a"], below: [] },
  ]);
});

test("draws a branch in a lane of its own that ends where it branched", () => {
  // "a" was restored after "b" was taken, and "c" taken from it.
  const rows = layoutSnapshotGraph([
    { id: "c", parent: "a" },
    { id: "b", parent: "a" },
    { id: "a", parent: null },
  ]);
  assert.deepEqual(rows, [
    { column: 0, above: [], below: ["a"] },
    { column: 1, above: ["a"], below: ["a", "a"] },
    { column: 0, above: ["a", "a"], below: [] },
  ]);
});

test("reuses a lane freed by a finished branch and ends lanes at parents not listed", () => {
  const rows = layoutSnapshotGraph([
    { id: "d", parent: "a" },
    { id: "c", parent: "b" },
    { id: "b", parent: "a" },
    { id: "a", parent: "elsewhere" },
    { id: "x", parent: null },
  ]);
  assert.deepEqual(
    rows.map((row) => row.column),
    [0, 1, 1, 0, 0],
  );
  assert.deepEqual(rows[3], { column: 0, above: ["a", "a"], below: [] });
});
