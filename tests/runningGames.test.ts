import assert from "node:assert/strict";
import test from "node:test";
import { watchRunningGames, type RunningGamesStatus } from "../src/features/games/runningGames.ts";

type Snapshot =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: { games: { gameId: string }[] } };

function setup(invoke: (command: string) => Promise<Snapshot>) {
  let tick = () => {};
  let visibilityChange = () => {};
  let cleared = false;
  let removed = false;
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: { invoke },
      setInterval(callback: () => void) { tick = callback; return 1; },
      clearInterval() { cleared = true; },
    },
    document: {
      visibilityState: "visible",
      addEventListener(_name: string, callback: () => void) { visibilityChange = callback; },
      removeEventListener() { removed = true; },
    },
  });
  return {
    tick: () => tick(),
    visible: () => visibilityChange(),
    cleanedUp: () => cleared && removed,
  };
}

const settle = () => new Promise<void>((resolve) => setImmediate(resolve));

test("tracks confirmed games, clears failed snapshots, and recovers without repeated errors", async () => {
  const snapshots: Snapshot[] = [
    { status: "loaded", result: { games: [{ gameId: "a" }] } },
    { status: "loaded", result: { games: [{ gameId: "a" }] } },
    { status: "loaded", result: { games: [{ gameId: "b" }] } },
    { status: "error", error: "monitor unavailable" },
    { status: "error", error: "monitor unavailable" },
    { status: "loaded", result: { games: [{ gameId: "b" }] } },
    { status: "loaded", result: { games: [] } },
  ];
  const env = setup(async (command) => {
    assert.equal(command, "get_running_games_snapshot");
    const snapshot = snapshots.shift();
    assert.ok(snapshot);
    return snapshot;
  });
  const originalError = console.error;
  const errors: unknown[][] = [];
  console.error = (...args) => errors.push(args);
  const states: RunningGamesStatus[] = [];
  const stop = watchRunningGames((state) => states.push(state));
  try {
    await settle();
    for (let i = 0; i < 6; i++) {
      env.tick();
      await settle();
    }
    assert.deepEqual(states, [
      { status: "loaded", gameIds: new Set(["a"]) },
      { status: "loaded", gameIds: new Set(["b"]) },
      { status: "error" },
      { status: "loaded", gameIds: new Set(["b"]) },
      { status: "loaded", gameIds: new Set() },
    ]);
    assert.equal(errors.length, 1);
  } finally {
    stop();
    console.error = originalError;
  }
  assert.ok(env.cleanedUp());
});

test("does not overlap requests or update after the list is closed", async () => {
  let calls = 0;
  let finish: (snapshot: Snapshot) => void = () => {};
  const env = setup(async () => {
    calls++;
    return new Promise<Snapshot>((resolve) => { finish = resolve; });
  });
  const states: RunningGamesStatus[] = [];
  const stop = watchRunningGames((state) => states.push(state));
  env.tick();
  env.visible();
  assert.equal(calls, 1);
  stop();
  finish({ status: "loaded", result: { games: [{ gameId: "a" }] } });
  await settle();
  env.tick();
  assert.equal(calls, 1);
  assert.deepEqual(states, []);
  assert.ok(env.cleanedUp());
});

test("retries rejected requests and distinguishes loading from an empty result", async () => {
  let calls = 0;
  const env = setup(async () => {
    calls++;
    if (calls === 1) throw new Error("IPC failed");
    if (calls === 2) return { status: "loading" };
    return { status: "loaded", result: { games: [] } };
  });

  const originalError = console.error;
  const errors: unknown[][] = [];
  console.error = (...args) => errors.push(args);
  const states: RunningGamesStatus[] = [];
  const stop = watchRunningGames((state) => states.push(state));
  try {
    await settle();
    env.tick();
    await settle();
    env.visible();
    await settle();
    assert.deepEqual(states, [
      { status: "error" },
      { status: "loading" },
      { status: "loaded", gameIds: new Set() },
    ]);
    assert.equal(errors.length, 1);
  } finally {
    stop();
    console.error = originalError;
  }
});

test("reports incomplete changes even when confirmed games stay the same", async () => {
  const snapshots = [
    { status: "loaded" as const, result: { games: [{ gameId: "a" }], incomplete: true } },
    { status: "loaded" as const, result: { games: [{ gameId: "a" }], incomplete: false } },
  ];
  const env = setup(async () => {
    const snapshot = snapshots.shift();
    assert.ok(snapshot);
    return snapshot;
  });
  const states: RunningGamesStatus[] = [];
  const completeness: boolean[] = [];
  const stop = watchRunningGames((state) => states.push(state), (_ids, incomplete) => completeness.push(incomplete));
  try {
    await settle();
    env.tick();
    await settle();
    assert.equal(states.length, 1);
    assert.deepEqual(completeness, [true, false]);
  } finally {
    stop();
  }
});
