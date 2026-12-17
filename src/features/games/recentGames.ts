import type { Game } from "@/gameData";
import type { useRunningGamesSnapshot } from "./runningGames";

const RECENT_GAMES = 6;

/** The games played last, except the running ones, as the home screen shows them. */
export function recentGames(games: Game[], running: ReturnType<typeof useRunningGamesSnapshot>): Game[] {
  const runningIds = new Set(running.status === "loaded" ? running.result.games.map((game) => game.gameId) : []);
  return games
    .filter((game): game is Game & { lastPlayedAt: string } => game.lastPlayedAt !== null)
    .filter((game) => !runningIds.has(game.gameId))
    .sort((a, b) => Date.parse(b.lastPlayedAt) - Date.parse(a.lastPlayedAt))
    .slice(0, RECENT_GAMES);
}
