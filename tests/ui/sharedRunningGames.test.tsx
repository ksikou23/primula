// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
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

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), emit: undefined as (() => void) | undefined }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
beforeEach(() => {
  mocks.listen.mockImplementation(async (_event: string, handler: () => void) => {
    mocks.emit = handler;
    return () => {};
  });
});
afterEach(() => {
  disposeRunningGames();
  vi.useRealTimers();
  vi.restoreAllMocks();
  mocks.invoke.mockReset();
  mocks.listen.mockReset();
  mocks.emit = undefined;
});
const game: RunningGame = { gameId: "game", title: "Game", executablePath: "game.exe", linkedId: null };
const loaded = (games = [game], uncertainGameIds: string[] = []) => ({
  status: "loaded",
  result: { games, incomplete: uncertainGameIds.length > 0, uncertainGameIds },
});

it("waits for the first completed monitor result and reads again when a change is reported", async () => {
  vi.useFakeTimers();
  mocks.invoke.mockResolvedValueOnce({ status: "loading" }).mockResolvedValue(loaded());
  let ready = false;
  const initialization = initializeRunningGames().then(() => {
    ready = true;
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(mocks.listen).toHaveBeenCalledWith("running-games-changed", expect.any(Function));
  expect(ready).toBe(false);
  mocks.emit!();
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
      await vi.advanceTimersByTimeAsync(9_000);
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    mocks.emit!();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(4);
    expect(mocks.invoke.mock.calls.every(([command]) => command === "get_running_games")).toBe(true);
    await act(async () => root.unmount());
    await vi.advanceTimersByTimeAsync(10_000);
    expect(mocks.invoke).toHaveBeenCalledTimes(5);
    disposeRunningGames();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(mocks.invoke).toHaveBeenCalledTimes(5);
  } finally {
    await act(async () => root.unmount());
  }
});

it("reads the first results again soon while the monitor is still loading or failing", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockResolvedValueOnce({ status: "loading" }).mockRejectedValueOnce("failed").mockResolvedValue(loaded());
  const initialization = initializeRunningGames();
  await vi.advanceTimersByTimeAsync(1000);
  expect(mocks.invoke).toHaveBeenCalledTimes(2);
  await initialization;
  await vi.advanceTimersByTimeAsync(1000);
  expect(mocks.invoke).toHaveBeenCalledTimes(3);
  await vi.advanceTimersByTimeAsync(5000);
  expect(mocks.invoke).toHaveBeenCalledTimes(3);
});

it("retains only previously running games whose current status is uncertain", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockResolvedValue(loaded([game, { ...game, gameId: "b" }]));
  await initializeRunningGames();
  expect([...getRetainedRunningGames()].sort()).toEqual(["b", "game"]);
  mocks.invoke.mockResolvedValue(loaded([{ ...game, gameId: "c" }], ["game", "unknown"]));
  await refreshRunningGames();
  expect([...getRetainedRunningGames()].sort()).toEqual(["c", "game"]);
  mocks.invoke.mockRejectedValue("failed");
  await refreshRunningGames();
  expect([...getRetainedRunningGames()].sort()).toEqual(["c", "game"]);
  mocks.invoke.mockResolvedValue(loaded([{ ...game, gameId: "c" }]));
  await refreshRunningGames();
  expect([...getRetainedRunningGames()]).toEqual(["c"]);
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
