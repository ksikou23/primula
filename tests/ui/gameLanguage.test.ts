// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import i18n from "i18next";
import { disposeGameData, getGameDataState, initializeGameData } from "../../src/gameData";
import { localizeGameData, sortForLanguage } from "../../src/features/games/gameLanguage";
import { parseStreamGame } from "../../src/features/remote/sessionApi";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const game = {
  title: "タイトル",
  executablePath: "C:\\Games\\Title\\game.exe",
  linkedId: 1,
  furigana: "タイトル",
  releaseDate: null,
  lastPlayedAt: null,
  totalPlaytimeSeconds: 0,
};
const data = gameDataFixture(
  [
    { ...game, gameId: "a", romanizedTitle: "Taitoru", vndbAliases: ["Alias"] },
    { ...game, gameId: "b", title: "名前のみ" },
  ],
  {
    brands: [
      { kind: "erogamescape", id: "1", name: "ブランド", furigana: null },
      { kind: "vndb", id: "p1", name: "ブランド", romanizedName: "Brand", furigana: null },
      { kind: "vndb", id: "p2", name: "Unused", furigana: null },
    ],
    games: [
      {
        gameId: "a",
        selection: { kind: "auto" },
        effective: { kind: "erogamescape", id: "1" },
        romanizedEffective: { kind: "vndb", id: "p1" },
      },
      { gameId: "b", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "1" } },
    ],
  },
);

afterEach(() => {
  disposeGameData();
  document.documentElement.lang = "";
});

it("keeps Japanese titles and brands in Japanese", () => {
  const shown = localizeGameData(data, "ja");
  expect(shown.games.map((item) => item.title)).toEqual(["タイトル", "名前のみ"]);
  expect(shown.brands.brands.map((brand) => brand.kind)).toEqual(["erogamescape"]);
  expect(shown.brands.games[0].effective).toEqual({ kind: "erogamescape", id: "1" });
});

it("shows romanized titles and brands in English, and still finds the Japanese title", () => {
  const shown = localizeGameData(data, "en");
  expect(shown.games.map((item) => item.title)).toEqual(["Taitoru", "名前のみ"]);
  expect(shown.games[0].vndbAliases).toEqual(["Alias", "タイトル"]);
  expect(shown.brands.games.map((item) => item.effective?.kind)).toEqual(["vndb", "erogamescape"]);
  expect(shown.brands.brands.find((brand) => brand.kind === "vndb")?.name).toBe("Brand");
});

it("sorts by title instead of reading outside Japanese", () => {
  expect(sortForLanguage("furigana", "en")).toBe("title_ascending");
  expect(sortForLanguage("furigana", "ja")).toBe("furigana");
  expect(sortForLanguage("recently_played", "en")).toBe("recently_played");
});

it("switches the loaded titles with the language, without loading them again", async () => {
  mocks.invoke.mockResolvedValue(data);
  await i18n.init({ lng: "ja", resources: { ja: {}, en: {} } });
  await initializeGameData();
  expect(getGameDataState().data?.gamesById.get("a")?.title).toBe("タイトル");
  await i18n.changeLanguage("en");
  expect(getGameDataState().data?.gamesById.get("a")?.title).toBe("Taitoru");
  await i18n.changeLanguage("ja");
  expect(getGameDataState().data?.gamesById.get("a")?.title).toBe("タイトル");
  expect(mocks.invoke).toHaveBeenCalledTimes(1);
});

it("shows the remote title in the browser's language, also from PCs that send only one", () => {
  const value = { gameId: "a", title: "タイトル", romanizedTitle: "Taitoru", quality: null };
  document.documentElement.lang = "en";
  expect(parseStreamGame(value)?.title).toBe("Taitoru");
  expect(parseStreamGame({ gameId: "a", title: "タイトル", quality: null })?.title).toBe("タイトル");
  document.documentElement.lang = "ja";
  expect(parseStreamGame(value)?.title).toBe("タイトル");
});
