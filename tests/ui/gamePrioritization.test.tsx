// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { GamesFeature } from "../../src/features/games/GamesFeature";

const mocks = vi.hoisted(() => {
  const t = (key: string) => key;
  return {
    invoke: vi.fn(),
    setUiSetting: vi.fn(),
    t,
    values: { gameSort: "recently_registered", gameSortReversed: false, prioritizeRunningGames: false },
    retained: new Set(["b"]),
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
  watchRunningGames: () => () => {},
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({ setVisibleThumbnailTargets: () => {} }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/games/GameCover", () => ({ GameCover: () => null }));

it("saves the toggle and applies the running-first order without changing the selected sort", async () => {
  const games = ["a", "b", "c"].map((gameId) => ({
    gameId, title: gameId, executablePath: `${gameId}.exe`, linkedId: null,
    furigana: null, releaseDate: null, lastPlayedAt: null, totalPlaytimeSeconds: 0,
  }));
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  mocks.setUiSetting.mockImplementation(async (_key: string, value: boolean) => {
    mocks.values.prioritizeRunningGames = value;
    return true;
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class { observe() {} disconnect() {} },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = () => root.render(<GamesFeature onOpenGame={() => {}} />);
  const titles = () => Array.from(container.querySelectorAll("li"), (item) => item.textContent);
  try {
    await act(async () => render());
    expect(titles()).toEqual(["a", "b", "c"]);
    const toggle = container.querySelector<HTMLButtonElement>('[role="switch"]')!;
    await act(async () => { toggle.click(); });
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
  }
});
