import { useGameData } from "@/gameData";

/** Gives the title to show for a game, for information that only carries the Japanese one. */
export function useGameTitle(): (gameId: string, title: string | null) => string | null {
  const { data } = useGameData();
  return (gameId, title) => data?.gamesById.get(gameId)?.title ?? title;
}
