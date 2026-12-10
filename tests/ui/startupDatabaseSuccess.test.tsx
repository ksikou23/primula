// @vitest-environment jsdom
import { act } from "react";
import { expect, it, vi } from "vitest";
import { disposeGameData } from "../../src/gameData";
import { disposeRunningGames } from "../../src/features/games/runningGames";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), initializeSettings: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("../../src/App", () => ({ default: () => <div>App ready</div> }));
vi.mock("../../src/settings", () => ({ initializeSettings: mocks.initializeSettings }));
vi.mock("../../src/i18n", () => ({
  default: { t: (key: string) => key },
  initializeLanguage: async () => {},
}));
vi.mock("../../src/theme", () => ({ initializeTheme: () => {} }));

// Importing the whole app counts toward the test time and can exceed the default 5 seconds on a busy PC.
it("waits for both shared database data and running games before displaying the app", async () => {
  mocks.initializeSettings.mockResolvedValue(undefined);
  let resolveData!: (data: unknown) => void;
  let resolveRunning!: (data: unknown) => void;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "check_game_database") return Promise.resolve();
    if (command === "get_game_data_snapshot")
      return new Promise((resolve) => {
        resolveData = resolve;
      });
    if (command === "get_running_games")
      return new Promise((resolve) => {
        resolveRunning = resolve;
      });
    if (command === "log_startup_timings") return Promise.resolve();
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  container.id = "root";
  document.body.appendChild(container);
  try {
    await act(async () => {
      await import("../../src/main");
    });
    expect(mocks.invoke).toHaveBeenCalledWith("check_game_database");
    expect(container.textContent).toBe("");
    await act(async () => resolveData({ games: [], brands: { brands: [], games: [] }, latestHistory: [] }));
    expect(container.textContent).toBe("");
    await act(async () =>
      resolveRunning({ status: "loaded", result: { games: [], incomplete: false, uncertainGameIds: [] } }),
    );
    expect(container.textContent).toBe("App ready");
    const report = mocks.invoke.mock.calls.find(([command]) => command === "log_startup_timings")?.[1].timings;
    expect(report).toMatchObject({
      outcome: "ready",
      timeOriginMs: expect.any(Number),
      moduleLoadedMs: expect.any(Number),
      settingsMs: expect.any(Number),
      languageThemeMs: expect.any(Number),
      databaseCheckMs: expect.any(Number),
      gameDataMs: expect.any(Number),
      runningGamesMs: expect.any(Number),
      appCommittedMs: expect.any(Number),
    });
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "log_startup_timings")).toHaveLength(1);
  } finally {
    container.remove();
    mocks.invoke.mockReset();
    disposeGameData();
    disposeRunningGames();
  }
}, 30_000);
