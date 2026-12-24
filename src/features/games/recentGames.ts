import type { useRunningGamesSnapshot } from "./runningGames";

const RECENT_GAMES = 6;

/**
 * The games played last, with the games not played yet at the time they were registered, except the running ones of
 * this PC, as the home screen shows them.
 */
export function recentGames<T extends { gameId: string; lastPlayedAt: string | null; registeredAt?: string }>(
  games: T[],
  running: ReturnType<typeof useRunningGamesSnapshot>,
): T[] {
  const runningIds = new Set(running.status === "loaded" ? running.result.games.map((game) => game.gameId) : []);
  return games
    .flatMap((game) => {
      const time = Date.parse(game.lastPlayedAt ?? game.registeredAt ?? "");
      return Number.isNaN(time) || runningIds.has(game.gameId) ? [] : [{ game, time }];
    })
    .sort((a, b) => b.time - a.time)
    .slice(0, RECENT_GAMES)
    .map(({ game }) => game);
}
