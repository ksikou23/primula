// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import {
  disposeRunningGames,
  getRetainedRunningGames,
  initializeRunningGames,
  refreshRunningGames,
  useRunningGames,
  useRunningGamesSnapshot,
  type RunningGame,
  type RunningGamesDisplaySnapshot,
} from "../../src/features/games/runningGames";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
afterEach(() => {
  disposeRunningGames();
  vi.useRealTimers();
  mocks.invoke.mockReset();
});
const game: RunningGame = { gameId: "game", title: "Game", executablePath: "game.exe", linkedId: null };
const loaded = (games = [game], uncertainGameIds: string[] = []) => ({
  status: "loaded",
  result: { games, incomplete: uncertainGameIds.length > 0, uncertainGameIds },
});

it("waits for the first completed monitor result and shares one poll across consumers", async () => {
  vi.useFakeTimers();
  mocks.invoke.mockResolvedValueOnce({ status: "loading" }).mockResolvedValue(loaded());
  let ready = false;
  const initialization = initializeRunningGames().then(() => {
    ready = true;
  });
  await vi.advanceTimersByTimeAsync(99);
  expect(ready).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  await initialization;
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const root = createRoot(document.createElement("div"));
  function Consumer() {
    return <span>{useRunningGamesSnapshot().status}</span>;
  }
  try {
    await act(async () =>
      root.render(
        <>
          <Consumer />
          <Consumer />
        </>,
      ),
    );
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
    expect(mocks.invoke.mock.calls.every(([command]) => command === "get_running_games")).toBe(true);
    await act(async () => root.unmount());
    await vi.advanceTimersByTimeAsync(1000);
    expect(mocks.invoke).toHaveBeenCalledTimes(4);
    disposeRunningGames();
    await vi.advanceTimersByTimeAsync(1000);
    expect(mocks.invoke).toHaveBeenCalledTimes(4);
  } finally {
    await act(async () => root.unmount());
  }
});

it("retains uncertain running games only until they are confirmed stopped", async () => {
  mocks.invoke.mockResolvedValue(loaded());
  await initializeRunningGames();
  mocks.invoke.mockResolvedValue(loaded([], ["game"]));
  await refreshRunningGames();
  expect([...getRetainedRunningGames()]).toEqual(["game"]);
  mocks.invoke.mockResolvedValue(loaded([]));
  await refreshRunningGames();
  expect([...getRetainedRunningGames()]).toEqual([]);
});

it("does not rerender unchanged polls and still reports errors and recovery", async () => {
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let result: RunningGamesDisplaySnapshot = {
    status: "loaded",
    result: { games: [game], incomplete: false, uncertainGameIds: [] },
  };
  mocks.invoke.mockImplementation(async () => structuredClone(result));
  await initializeRunningGames();
  let displayRenders = 0;
  let statusRenders = 0;
  function Display() {
    useRunningGamesSnapshot();
    displayRenders++;
    return null;
  }
  function Status() {
    useRunningGames();
    statusRenders++;
    return null;
  }
  const root = createRoot(document.createElement("div"));
  try {
    await act(async () =>
      root.render(
        <>
          <Display />
          <Status />
        </>,
      ),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect([displayRenders, statusRenders]).toEqual([1, 1]);
    result = { status: "error", error: "running_games_error" };
    await act(async () => {
      await refreshRunningGames();
    });
    expect([displayRenders, statusRenders]).toEqual([2, 2]);
    await act(async () => {
      await refreshRunningGames();
    });
    expect([displayRenders, statusRenders]).toEqual([2, 2]);
    result = { status: "error", error: "unsupported_platform" };
    await act(async () => {
      await refreshRunningGames();
    });
    expect([displayRenders, statusRenders]).toEqual([3, 2]);
    result = { status: "loaded", result: { games: [game], incomplete: false, uncertainGameIds: [] } };
    await act(async () => {
      await refreshRunningGames();
    });
    expect([displayRenders, statusRenders]).toEqual([4, 3]);
  } finally {
    await act(async () => root.unmount());
  }
});

it("updates titles, links, paths, and foreground order without rerendering unchanged badges", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let games = [game, { ...game, gameId: "other" }];
  mocks.invoke.mockImplementation(async () => loaded(structuredClone(games)));
  await initializeRunningGames();
  let displayRenders = 0;
  let statusRenders = 0;
  function Display() {
    useRunningGamesSnapshot();
    displayRenders++;
    return null;
  }
  function Status() {
    useRunningGames();
    statusRenders++;
    return null;
  }
  const root = createRoot(document.createElement("div"));
  try {
    await act(async () =>
      root.render(
        <>
          <Display />
          <Status />
        </>,
      ),
    );
    games = [...games].reverse();
    await act(async () => {
      await refreshRunningGames();
    });
    expect([displayRenders, statusRenders]).toEqual([2, 1]);
    let expectedRenders = 2;
    for (const update of [{ title: "Renamed" }, { linkedId: 123 }, { executablePath: "other.exe" }]) {
      games = [{ ...games[0], ...update }, games[1]];
      await act(async () => {
        await refreshRunningGames();
      });
      expect([displayRenders, statusRenders]).toEqual([++expectedRenders, 1]);
    }
    games = [];
    await act(async () => {
      await refreshRunningGames();
    });
    expect(statusRenders).toBe(2);
  } finally {
    await act(async () => root.unmount());
  }
});
