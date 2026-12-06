// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { SearchBar } from "../../src/features/search/SearchBar";
import type { Game } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(async () => {}), build: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "ja", resolvedLanguage: "ja" } }),
}));
vi.mock("../../src/features/search/japaneseReading", () => ({ japaneseReading: {} }));
vi.mock("../../src/features/search/searchIndex", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../src/features/search/searchIndex")>();
  return {
    ...original,
    buildSearchIndex: async (data: { games: Game[] }) => {
      mocks.build();
      return {
        candidates: data.games.map((game) => ({
          kind: "game",
          id: game.gameId,
          title: game.title,
          game,
          terms: [{ value: "game", priority: 0 }],
        })),
        readingError: false,
      };
    },
  };
});

afterEach(() => {
  mocks.invoke.mockClear();
  mocks.build.mockReset();
});

const game: Game = {
  gameId: "game",
  title: "Game",
  executablePath: "game.exe",
  linkedId: null,
  furigana: null,
  vndbAliases: [],
  releaseDate: null,
  lastPlayedAt: null,
  totalPlaytimeSeconds: 0,
};

it("builds the search index again only when names or readings change, and opens the current game", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onOpenGame = vi.fn();
  const render = (games: Game[]) =>
    act(async () =>
      root.render(
        <SearchBar data={gameDataFixture(games)} dataError={false} onOpenGame={onOpenGame} onOpenBrand={() => {}} />,
      ),
    );
  try {
    await render([game]);
    expect(mocks.build).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_search_terms", expect.anything());
    const played = { ...game, totalPlaytimeSeconds: 60, lastPlayedAt: "2026-12-07T00:00:00Z" };
    await render([played]);
    expect(mocks.build).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    await render([{ ...played, furigana: "縺偵・繧" }]);
    expect(mocks.build).toHaveBeenCalledTimes(2);
    await render([{ ...played, furigana: "縺偵・繧", totalPlaytimeSeconds: 120 }]);

    const input = container.querySelector("input")!;
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      setValue.call(input, "Game");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const option = [...container.querySelectorAll<HTMLElement>("[role=option]")][0];
    expect(option).toBeTruthy();
    await act(async () => {
      option.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
      option.click();
    });
    expect(onOpenGame).toHaveBeenCalledWith(expect.objectContaining({ totalPlaytimeSeconds: 120 }));
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
