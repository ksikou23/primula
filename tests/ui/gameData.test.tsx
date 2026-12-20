// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, useLayoutEffect } from "react";
import { createRoot } from "react-dom/client";
import { DailyReviewFeature } from "../../src/features/playtime/DailyReviewFeature";
import {
  disposeGameData,
  getGameDataState,
  initializeGameData,
  initialPlaytimeHistory,
  refreshGameData,
} from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    playtime: { displayDays: false, displayFormat: "colon" },
  }),
}));
vi.mock("../../src/features/playtime/DayTimeline", () => ({
  DayTimeline: ({ activities }: { activities: { playtimeSeconds: number }[] }) => (
    <div>seconds:{activities[0].playtimeSeconds}</div>
  ),
}));
vi.mock("../../src/features/playtime/PlaytimeHistoryDateSelector", () => ({
  PlaytimeHistoryDateSelector: ({ selectedDate }: { selectedDate: string }) => <div>{selectedDate}</div>,
}));
const reviewProps = { reviewPeriod: null, onReviewPeriodChange: () => {}, onOpenGame: () => {} };
const games = ["a", "b", "empty"].map((gameId) => ({
  gameId,
  title: gameId,
  executablePath: `${gameId}.exe`,
  linkedId: null,
  furigana: null,
  releaseDate: null,
  lastPlayedAt: null,
  totalPlaytimeSeconds: 0,
  vndbAliases: [],
}));

beforeEach(() => {
  vi.useFakeTimers();
  mocks.listen.mockResolvedValue(() => {});
});
afterEach(() => {
  disposeGameData();
  vi.useRealTimers();
  vi.restoreAllMocks();
  mocks.invoke.mockReset();
  mocks.listen.mockReset();
});

it("subscribes before reading and discards a result invalidated by an in-flight update", async () => {
  const callbacks = new Map<string, (event: { payload: string[] }) => void>();
  mocks.listen.mockImplementation(async (event: string, callback: (event: { payload: string[] }) => void) => {
    callbacks.set(event, callback);
    return () => {};
  });
  let resolveOld!: (data: unknown) => void;
  const latest = gameDataFixture(games);
  mocks.invoke
    .mockImplementationOnce(() => {
      expect(callbacks.size).toBe(3);
      return new Promise((resolve) => {
        resolveOld = resolve;
      });
    })
    .mockResolvedValue(latest);
  const ready = initializeGameData();
  await vi.advanceTimersByTimeAsync(0);
  callbacks.get("playtime-saved")!({ payload: [] });
  resolveOld(gameDataFixture([]));
  await ready;
  expect(mocks.invoke).toHaveBeenCalledTimes(2);
  expect(getGameDataState().data?.games).toEqual(games);
  expect(getGameDataState().revision).toBe(1);
});

it("updates the displayed previous day when a save arrives between rendering and subscribing", async () => {
  vi.setSystemTime(new Date(2026, 10, 25, 0, 0, 1));
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const minutes = Array(180).fill(0);
  let data = gameDataFixture(games);
  data.latestHistory[0].record = { date: "2026-11-24", playtimeSeconds: 10, activityMinutes: minutes };
  let save!: (event: { payload: string[] }) => void;
  mocks.listen.mockImplementation(async (name: string, callback: typeof save) => {
    if (name === "playtime-saved") save = callback;
    return () => {};
  });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return structuredClone(data);
    if (command === "get_playtime_days")
      return [
        { date: "2026-11-24", playtimeSeconds: 20 },
        { date: "2026-11-25", playtimeSeconds: 5 },
      ];
    if (command === "get_playtime_history")
      return {
        date: "2026-11-24",
        activities: [{ gameId: "a", title: "a", playtimeSeconds: 20, activityMinutes: minutes }],
      };
    throw new Error(`Unexpected command: ${command}`);
  });
  await initializeGameData();
  const container = document.createElement("div");
  const root = createRoot(container);
  function SaveDuringMount() {
    useLayoutEffect(() => {
      data = gameDataFixture(games);
      data.latestHistory[0].record = { date: "2026-11-25", playtimeSeconds: 5, activityMinutes: minutes };
      save({ payload: ["2026-11-24", "2026-11-25"] });
    }, []);
    return <DailyReviewFeature {...reviewProps} />;
  }
  try {
    await act(async () => root.render(<SaveDuringMount />));
    expect(container.textContent).toContain("2026-11-24");
    expect(container.textContent).toContain("seconds:20");
    expect(mocks.invoke).toHaveBeenCalledWith("get_playtime_history", { gameId: null, date: "2026-11-24" });
    expect(mocks.listen.mock.calls.filter(([name]) => name === "playtime-saved")).toHaveLength(1);
    mocks.invoke.mockClear();
    await act(async () => root.render(<DailyReviewFeature key="reopened" {...reviewProps} />));
    expect(container.textContent).toContain("2026-11-25");
    expect(container.textContent).toContain("seconds:5");
    expect(mocks.invoke.mock.calls.some(([command]) => command === "get_playtime_history")).toBe(false);
  } finally {
    await act(async () => root.unmount());
  }
});

it("reconnects a failed subscription and resynchronizes the database", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.listen.mockRejectedValueOnce(new Error("listen failed")).mockResolvedValue(() => {});
  mocks.invoke.mockResolvedValue(gameDataFixture(games));
  await initializeGameData();
  expect(getGameDataState().notificationError).toBe(true);
  mocks.invoke.mockResolvedValue(gameDataFixture([]));
  await vi.advanceTimersByTimeAsync(1000);
  expect(getGameDataState().notificationError).toBe(false);
  expect(getGameDataState().data?.games).toEqual([]);
  expect(mocks.invoke).toHaveBeenCalledTimes(2);
});

it("keeps the last consistent snapshot on failure and clears the error after recovery", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockResolvedValue(gameDataFixture(games));
  await initializeGameData();
  const previous = getGameDataState().data;
  mocks.invoke.mockRejectedValueOnce(new Error("database failed"));
  await expect(refreshGameData()).rejects.toThrow("database failed");
  expect(getGameDataState().data).toBe(previous);
  expect(getGameDataState().error).toBeInstanceOf(Error);
  await refreshGameData();
  expect(getGameDataState().error).toBeNull();
});

it("does not restart a disposed initialization when subscriptions complete later", async () => {
  const pending: ((stop: () => void) => void)[] = [];
  const stop = vi.fn();
  mocks.listen.mockImplementation(
    () =>
      new Promise((resolve) => {
        pending.push(resolve);
      }),
  );
  const ready = initializeGameData();
  disposeGameData();
  for (const resolve of pending) resolve(stop);
  await ready;
  expect(stop).toHaveBeenCalledTimes(3);
  expect(mocks.invoke).not.toHaveBeenCalled();
});

it("derives the global latest day from per-game records with the existing activity shape", async () => {
  const data = gameDataFixture(games);
  const minutes = Array(180).fill(0);
  data.latestHistory[0].record = { date: "2026-01-31", playtimeSeconds: 10, activityMinutes: minutes };
  data.latestHistory[1].record = { date: "2026-01-30", playtimeSeconds: 20, activityMinutes: minutes };
  mocks.invoke.mockResolvedValue(data);
  await initializeGameData();
  const snapshot = getGameDataState().data!;
  expect(initialPlaytimeHistory(snapshot, undefined, "2026-02-01")).toEqual({
    date: "2026-01-31",
    activities: [{ gameId: "a", title: "a", playtimeSeconds: 10, activityMinutes: minutes }],
  });
  expect(initialPlaytimeHistory(snapshot, "b", "2026-02-01").date).toBe("2026-01-30");
  expect(initialPlaytimeHistory(snapshot, "empty", "2026-02-01")).toEqual({ date: "2026-02-01", activities: [] });
  expect(() => initialPlaytimeHistory(snapshot, "missing")).toThrow();
});

it("keeps the snapshot when a reload returns the same data", async () => {
  mocks.invoke.mockImplementation(async () => gameDataFixture(games));
  await initializeGameData();
  const loaded = getGameDataState();
  await refreshGameData();
  expect(mocks.invoke).toHaveBeenCalledTimes(2);
  expect(getGameDataState()).toBe(loaded);
  mocks.invoke.mockImplementation(async () =>
    gameDataFixture([{ ...games[0], totalPlaytimeSeconds: 60 }, ...games.slice(1)]),
  );
  await refreshGameData();
  expect(getGameDataState()).not.toBe(loaded);
  expect(getGameDataState().revision).toBe(loaded.revision + 1);
  expect(getGameDataState().data?.games[0].totalPlaytimeSeconds).toBe(60);
  expect(getGameDataState().data?.games[1]).toBe(loaded.data?.games[1]);
  expect(getGameDataState().data?.gamesById.get("b")).toBe(loaded.data?.games[1]);
});
