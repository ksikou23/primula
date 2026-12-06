// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { GamesFeature } from "../../src/features/games/GamesFeature";
import type { RunningGamesStatus } from "../../src/features/games/runningGames";
import { initializeGameData, disposeGameData, refreshGameData } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => {
  const t = (key: string) => key;
  return {
    invoke: vi.fn(),
    setUiSetting: vi.fn(),
    t,
    values: { gameSort: "recently_registered", gameSortReversed: false, prioritizeRunningGames: false },
    retained: new Set(["b"]),
    running: { status: "loading" } as RunningGamesStatus,
    coverRenders: new Map<string, number>(),
  };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: mocks.t, i18n: { language: "en", getFixedT: () => mocks.t } }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ values: mocks.values, saving: {} }),
  setUiSetting: mocks.setUiSetting,
}));
vi.mock("../../src/features/games/runningGames", () => ({
  useRetainedRunningGames: () => mocks.retained,
  useRunningGames: () => mocks.running,
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({ setVisibleThumbnailTargets: () => {} }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/games/GameCover", () => ({
  GameCover: ({ gameId, onOpen }: { gameId: string; onOpen: () => void }) => {
    mocks.coverRenders.set(gameId, (mocks.coverRenders.get(gameId) ?? 0) + 1);
    return <button aria-label={`cover-${gameId}`} onClick={onOpen} />;
  },
}));

it("saves the toggle and applies the running-first order without changing the selected sort", async () => {
  const games = ["a", "b", "c"].map((gameId) => ({
    gameId,
    title: gameId,
    executablePath: `${gameId}.exe`,
    linkedId: null,
    furigana: null,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 0,
  }));
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games);
    throw new Error(`Unexpected command: ${command}`);
  });

  mocks.setUiSetting.mockImplementation(async (_key: string, value: boolean) => {
    mocks.values.prioritizeRunningGames = value;
    return true;
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = () => root.render(<GamesFeature onOpenGame={() => {}} />);
  const titles = () => Array.from(container.querySelectorAll("li"), (item) => item.textContent);
  try {
    await initializeGameData();
    await act(async () => render());
    expect(titles()).toEqual(["a", "b", "c"]);
    const toggle = container.querySelector<HTMLButtonElement>('[role="switch"]')!;
    await act(async () => {
      toggle.click();
    });
    expect(mocks.setUiSetting).toHaveBeenCalledWith("prioritizeRunningGames", true);
    await act(async () => render());
    expect(titles()).toEqual(["b", "a", "c"]);
    expect(mocks.values.gameSort).toBe("recently_registered");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    mocks.setUiSetting.mockReset();
    mocks.values.prioritizeRunningGames = false;
    disposeGameData();
  }
});

it("passes confirmed running state from both cover and title, leaving unknown state unset", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot")
      return gameDataFixture(
        ["a", "b"].map((gameId) => ({
          gameId,
          title: gameId,
          executablePath: `${gameId}.exe`,
          linkedId: null,
          furigana: null,
          releaseDate: null,
          lastPlayedAt: null,
          totalPlaytimeSeconds: 0,
        })),
      );
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  const title = (name: string) =>
    Array.from(container.querySelectorAll("button")).find((button) => button.textContent === name)!;
  try {
    await initializeGameData();
    await act(async () => root.render(<GamesFeature onOpenGame={openGame} />));
    await act(async () => {
      title("a").click();
    });
    expect(openGame).toHaveBeenLastCalledWith("a", {
      title: "a",
      executablePath: "a.exe",
      linkedId: null,
      initialRunning: undefined,
    });
    await act(async () => {
      mocks.running = { status: "loaded", gameIds: new Set(["b"]) };
      root.render(<GamesFeature onOpenGame={openGame} />);
    });
    await act(async () => {
      title("a").click();
    });
    expect(openGame).toHaveBeenLastCalledWith("a", {
      title: "a",
      executablePath: "a.exe",
      linkedId: null,
      initialRunning: false,
    });
    await act(async () => {
      container.querySelector<HTMLButtonElement>('[aria-label="cover-b"]')!.click();
    });
    expect(openGame).toHaveBeenLastCalledWith("b", {
      title: "b",
      executablePath: "b.exe",
      linkedId: null,
      initialRunning: true,
    });
    await act(async () => {
      mocks.running = { status: "error" };
      root.render(<GamesFeature onOpenGame={openGame} />);
    });
    await act(async () => {
      title("b").click();
    });
    expect(openGame).toHaveBeenLastCalledWith("b", {
      title: "b",
      executablePath: "b.exe",
      linkedId: null,
      initialRunning: undefined,
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    mocks.running = { status: "loading" };
    disposeGameData();
  }
});

it("renders again only the cards of games that changed and opens them with the current callback", async () => {
  const games = ["a", "b"].map((gameId) => ({
    gameId,
    title: gameId,
    executablePath: `${gameId}.exe`,
    linkedId: null,
    furigana: null,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 0,
  }));
  let current = games;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(current);
    throw new Error(`Unexpected command: ${command}`);
  });
  mocks.values.prioritizeRunningGames = false;
  mocks.running = { status: "loaded", gameIds: new Set(["a"]) };
  mocks.coverRenders.clear();
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const opened: unknown[] = [];
  const render = (label: string) =>
    root.render(<GamesFeature onOpenGame={(gameId, initial) => opened.push([label, gameId, initial])} />);
  try {
    await initializeGameData();
    await act(async () => render("first"));
    expect(Object.fromEntries(mocks.coverRenders)).toEqual({ a: 1, b: 1 });
    current = [{ ...games[0], title: "renamed" }, games[1]];
    await act(async () => {
      await refreshGameData();
    });
    expect(Object.fromEntries(mocks.coverRenders)).toEqual({ a: 2, b: 1 });
    await act(async () => render("second"));
    expect(Object.fromEntries(mocks.coverRenders)).toEqual({ a: 2, b: 1 });
    await act(async () => container.querySelector<HTMLButtonElement>("[aria-label=cover-a]")!.click());
    expect(opened).toEqual([
      ["second", "a", { title: "renamed", executablePath: "a.exe", linkedId: null, initialRunning: true }],
    ]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    disposeGameData();
    mocks.running = { status: "loading" };
  }
});
