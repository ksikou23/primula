import type { useRunningGamesSnapshot } from "./runningGames";

const RECENT_GAMES = 6;

/** The games played last, except the running ones of this PC, as the home screen shows them. */
export function recentGames<T extends { gameId: string; lastPlayedAt: string | null }>(
  games: T[],
  running: ReturnType<typeof useRunningGamesSnapshot>,
): T[] {
  const runningIds = new Set(running.status === "loaded" ? running.result.games.map((game) => game.gameId) : []);
  return games
    .filter((game): game is T & { lastPlayedAt: string } => game.lastPlayedAt !== null)
    .filter((game) => !runningIds.has(game.gameId))
    .sort((a, b) => Date.parse(b.lastPlayedAt) - Date.parse(a.lastPlayedAt))
    .slice(0, RECENT_GAMES);
}
