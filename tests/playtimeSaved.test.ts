import assert from "node:assert/strict";
import test from "node:test";
import {
  historyNeedsUpdate,
  recordPlaytimeSave,
  type PlaytimeSaved,
} from "../src/features/playtime/usePlaytimeSaved.ts";

test("coalesced save notifications refresh only affected dates", () => {
  const initial: PlaytimeSaved = {
    initialized: true,
    error: false,
    revision: 0,
    dateRevisions: {},
    resyncRevision: 0,
  };
  const first = recordPlaytimeSave(initial, ["2026-01-01", "2026-01-02"]);
  const second = recordPlaytimeSave(first, ["2026-01-03"]);

  assert.equal(historyNeedsUpdate(second, 0, "2026-01-01"), true);
  assert.equal(historyNeedsUpdate(second, 0, "2026-01-02"), true);
  assert.equal(historyNeedsUpdate(second, 1, "2026-01-01"), false);
  assert.equal(historyNeedsUpdate(second, 1, "2026-01-03"), true);
  assert.equal(historyNeedsUpdate(second, 0, "2025-12-31"), false);
  assert.equal(historyNeedsUpdate(second, 0, null), true);
  assert.equal(historyNeedsUpdate(second, 2, "2026-01-03"), false);
});

test("reconnection refreshes the selected date even without a saved date payload", () => {
  const saved: PlaytimeSaved = {
    initialized: true,
    error: false,
    revision: 3,
    dateRevisions: {},
    resyncRevision: 3,
  };
  assert.equal(historyNeedsUpdate(saved, 2, "2026-01-01"), true);
  assert.equal(historyNeedsUpdate(saved, 3, "2026-01-01"), false);
});
