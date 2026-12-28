// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { RunningGames } from "../../src/features/home/RunningGames";
import { initializeRunningGames, disposeRunningGames } from "../../src/features/games/runningGames";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => null }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ playtime: { displayDays: false, displayFormat: "colon" } }),
}));

it.each(["running_games_error", "unsupported_platform"])(
  "handles %s according to whether it can recover automatically",
  async (error) => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.listen.mockResolvedValue(() => {});
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "refresh_running_games_for_update") return;
      if (command === "get_running_games") return { status: "error", error };
      if (command === "get_playtime_status") return { games: [], notices: [], shutdownFailed: false };
      if (command === "get_playtime_settings") return {};
      throw new Error(`Unexpected command: ${command}`);
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await initializeRunningGames();
      await act(async () => root.render(<RunningGames thumbnailRevision={() => ""} onOpenGame={() => {}} />));
      if (error === "unsupported_platform") {
        expect(container.textContent).toContain("home.runningGamesUnsupported");
      } else {
        expect(container.textContent).not.toContain("home.runningGamesError");
        await act(async () => {
          await vi.advanceTimersByTimeAsync(3000);
        });
        expect(container.textContent).toContain("home.runningGamesError");
      }
    } finally {
      await act(async () => root.unmount());
      container.remove();
      vi.useRealTimers();
      vi.restoreAllMocks();
      mocks.invoke.mockReset();
      mocks.listen.mockReset();
      disposeRunningGames();
    }
  },
);

it("shows a running game without launching it and retains an error if it exits", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.listen.mockResolvedValue(() => {});
  let games = [{ gameId: "game-1", title: "Game", executablePath: "C:\\game.exe", linkedId: null }];
  let rejectShow!: (reason: string) => void;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "refresh_running_games_for_update") return Promise.resolve();
    if (command === "get_running_games")
      return Promise.resolve({ status: "loaded", result: { games, incomplete: false, uncertainGameIds: [] } });
    if (command === "get_playtime_status") return Promise.resolve({ games: [], notices: [], shutdownFailed: false });
    if (command === "get_playtime_settings") return Promise.resolve({});
    if (command === "show_running_game")
      return new Promise((_, reject) => {
        rejectShow = reject;
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  try {
    await initializeRunningGames();
    await act(async () => root.render(<RunningGames thumbnailRevision={() => ""} onOpenGame={openGame} />));
    const title = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "Game")!;
    await act(async () => {
      title.click();
    });
    expect(openGame).toHaveBeenCalledWith("game-1", {
      title: "Game",
      executablePath: "C:\\game.exe",
      linkedId: null,
      initialRunning: true,
    });
    const show = container.querySelector<HTMLButtonElement>('[aria-label="home.showGame"]')!;
    await act(async () => {
      show.click();
      show.click();
    });
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "show_running_game")).toHaveLength(1);
    expect(mocks.invoke).toHaveBeenCalledWith("show_running_game", { gameId: "game-1" });
    expect(show.disabled).toBe(true);
    games = [];
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    await act(async () => {
      rejectShow("focus_error");
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("games.focusError");
    expect(mocks.invoke.mock.calls.some(([command]) => command === "launch_game")).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
    mocks.listen.mockReset();
    disposeRunningGames();
  }
});

it("reads the audio again when background muting starts or finishes", async () => {
  vi.useFakeTimers();
  const listeners = new Map<string, () => void>();
  mocks.listen.mockImplementation(async (event: string, listener: () => void) => {
    listeners.set(event, listener);
    return () => listeners.delete(event);
  });
  let muted = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "refresh_running_games_for_update") return;
    if (command === "get_running_games")
      return {
        status: "loaded",
        result: {
          games: [{ gameId: "game-1", title: "Game", executablePath: "C:\\game.exe", linkedId: null }],
          incomplete: false,
          uncertainGameIds: [],
        },
      };
    if (command === "get_playtime_status") return { games: [], notices: [], shutdownFailed: false };
    if (command === "get_playtime_settings") return {};
    if (command === "get_running_games_audio")
      return [{ audio: { volume: { percent: 40, muted }, outputs: [], isolated: false } }];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const muteButton = () => container.querySelector<HTMLButtonElement>("button[aria-pressed]")!;
  try {
    await initializeRunningGames();
    await act(async () => root.render(<RunningGames thumbnailRevision={() => ""} onOpenGame={() => {}} />));
    expect(muteButton().getAttribute("aria-pressed")).toBe("false");

    muted = true;
    await act(async () => listeners.get("background-audio-changed")!());
    expect(muteButton().getAttribute("aria-pressed")).toBe("true");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
    mocks.listen.mockReset();
    disposeRunningGames();
  }
  expect(listeners.has("background-audio-changed")).toBe(false);
});

it("reads the playtime when it is saved or the window regains focus instead of every second", async () => {
  vi.useFakeTimers();
  const listeners = new Map<string, () => void>();
  mocks.listen.mockImplementation(async (event: string, listener: () => void) => {
    listeners.set(event, listener);
    return () => listeners.delete(event);
  });
  let totalSeconds = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_running_games")
      return {
        status: "loaded",
        result: {
          games: [{ gameId: "game-1", title: "Game", executablePath: "C:\\game.exe", linkedId: null }],
          incomplete: false,
          uncertainGameIds: [],
        },
      };
    if (command === "get_playtime_status")
      return {
        games: [{ gameId: "game-1", totalSeconds, sessionSeconds: totalSeconds }],
        notices: [],
        shutdownFailed: false,
      };
    if (command === "get_running_games_audio") return [{ error: "audio_unavailable" }];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const reads = () => mocks.invoke.mock.calls.filter(([command]) => command === "get_playtime_status").length;
  try {
    await initializeRunningGames();
    await act(async () => root.render(<RunningGames thumbnailRevision={() => ""} onOpenGame={() => {}} />));
    expect(reads()).toBe(1);
    expect(container.textContent).toContain("playtime.total");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    expect(reads()).toBe(1);

    totalSeconds = 120;
    await act(async () => listeners.get("playtime-saved")!());
    expect(reads()).toBe(2);
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(reads()).toBe(3);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
    mocks.listen.mockReset();
    disposeRunningGames();
  }
});
