import type { GameData } from "../../gameData";
import type { GameSort } from "../../settings";
import { brandKey } from "../brands/brands";

/** Whether titles and brands are shown romanized, for people who may not read Japanese. */
export function showsRomanized(language: string): boolean {
  return !language.startsWith("ja");
}

export function titleForLanguage(
  title: string | null,
  romanizedTitle: string | null | undefined,
  language: string,
): string | null {
  return showsRomanized(language) ? (romanizedTitle ?? title) : title;
}

/** Romanized titles have no Japanese readings to sort by, so they are sorted by title instead. */
export function sortForLanguage(sort: GameSort, language: string): GameSort {
  return sort === "furigana" && showsRomanized(language) ? "title_ascending" : sort;
}

/** Puts the titles and brands to show in the given language where the screens read them. */
export function localizeGameData(data: GameData, language: string): GameData {
  const romanized = showsRomanized(language);
  const games = data.brands.games.map((game) => ({
    ...game,
    effective: romanized ? (game.romanizedEffective ?? game.effective) : game.effective,
  }));
  const shownBrands = new Set(games.flatMap((game) => (game.effective ? [brandKey(game.effective)] : [])));
  return {
    ...data,
    games: data.games.map((game) =>
      romanized && game.romanizedTitle
        ? {
            ...game,
            title: game.romanizedTitle,
            // The other title still finds the game.
            vndbAliases:
              game.title && !game.vndbAliases.includes(game.title)
                ? [...game.vndbAliases, game.title]
                : game.vndbAliases,
          }
        : game,
    ),
    brands: {
      games,
      // VNDB's developers only ever stand in for a game's own brand, so the unused ones are left out.
      brands: data.brands.brands
        .filter((brand) => brand.kind !== "vndb" || shownBrands.has(brandKey(brand)))
        .map((brand) => (romanized && brand.romanizedName ? { ...brand, name: brand.romanizedName } : brand)),
    },
  };
}
