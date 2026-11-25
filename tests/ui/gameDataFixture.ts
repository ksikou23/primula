import type { Game, GameData } from "../../src/gameData";
import type { BrandSnapshot } from "../../src/features/brands/brands";

export function gameDataFixture(games: Game[], brands: BrandSnapshot = { brands: [], games: [] }): GameData {
  return { games, brands, latestHistory: games.map(({ gameId }) => ({ gameId, record: null })) };
}
