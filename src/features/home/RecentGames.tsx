import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useGameData } from "@/gameData";
import { GameCover } from "../games/GameCover";
import type { InitialGameDetails } from "../games/GameDetailFeature";
import { recentGames } from "../games/recentGames";
import { useRunningGamesSnapshot } from "../games/runningGames";

// One row of RECENT_GAMES: narrower windows leave out the last ones.
const rowClasses = ["", "", "", "hidden @xl:block", "hidden @3xl:block", "hidden @3xl:block"];

/** The games played last, except the running ones, to play them again. */
export function RecentGames({
  thumbnailRevision,
  onOpenGame,
}: {
  thumbnailRevision: (gameId: string) => string;
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
}) {
  const { t } = useTranslation();
  const { data } = useGameData();
  const running = useRunningGamesSnapshot();
  const games = useMemo(() => recentGames(data?.games ?? [], running), [data, running]);

  if (data?.games.length === 0) return <p className="text-sm text-muted-foreground">{t("home.noGames")}</p>;
  if (games.length === 0) return null;

  return (
    <section className="@container space-y-4">
      <h2 className="text-lg font-semibold">{t("home.recentGamesTitle")}</h2>
      <ul className="grid grid-cols-3 gap-4 @xl:grid-cols-4 @3xl:grid-cols-6">
        {games.map((game, index) => {
          const open = () => onOpenGame(game.gameId, game);
          return (
            <li key={game.gameId} className={rowClasses[index]}>
              <GameCover
                gameId={game.gameId}
                title={game.title}
                revision={thumbnailRevision(game.gameId)}
                onOpen={open}
              />
              <button
                type="button"
                className="mt-2 w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
                title={game.title ?? undefined}
                onClick={open}
              >
                <span className="line-clamp-2 break-words text-sm font-medium">
                  {game.title ?? t("games.unknownTitle")}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
