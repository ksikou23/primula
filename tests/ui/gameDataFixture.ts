import type { Game, GameData } from "../../src/gameData";
import type { BrandSnapshot } from "../../src/features/brands/brands";

type GameFixture = Omit<Game, "vndbAliases"> & { vndbAliases?: string[] };

export function gameDataFixture(games: GameFixture[], brands: BrandSnapshot = { brands: [], games: [] }): GameData {
  return {
    games: games.map((game) => ({ ...game, vndbAliases: game.vndbAliases ?? [] })),
    brands,
    latestHistory: games.map(({ gameId }) => ({ gameId, record: null })),
  };
}
