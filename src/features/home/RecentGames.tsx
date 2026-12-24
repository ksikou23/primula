import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useGameData, type Game } from "@/gameData";
import { GameCover } from "../games/GameCover";
import type { InitialGameDetails } from "../games/GameDetailFeature";
import { titleForLanguage } from "../games/gameLanguage";
import { PeerGameListItem } from "../games/PeerGameListItem";
import { usePeerGames, type PeerGame } from "../games/peerGames";
import { recentGames } from "../games/recentGames";
import { useRunningGamesSnapshot } from "../games/runningGames";

// One row of RECENT_GAMES: narrower windows leave out the last ones.
const rowClasses = ["", "", "", "hidden @xl:block", "hidden @3xl:block", "hidden @3xl:block"];

/** The games played last or registered last and not played yet on this PC, and those played last on the other PCs, except the running ones of this PC, to play them again. */
export function RecentGames({
  thumbnailRevision,
  onOpenGame,
  onOpenPeerGame,
}: {
  thumbnailRevision: (gameId: string) => string;
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
  onOpenPeerGame?: (game: PeerGame) => void;
}) {
  const { t, i18n } = useTranslation();
  const { data } = useGameData();
  const peerGames = usePeerGames();
  const running = useRunningGamesSnapshot();
  const language = i18n.resolvedLanguage ?? i18n.language;
  const games = useMemo(
    () =>
      recentGames<Game | PeerGame>(
        [
          ...(data?.games ?? []),
          // In the title for the language, as the list of all games shows them.
          ...peerGames.games.map((game) => ({
            ...game,
            title: titleForLanguage(game.title, game.romanizedTitle, language),
          })),
        ],
        running,
      ),
    [data, peerGames, language, running],
  );

  const noGames = data?.games.length === 0 && <p className="text-sm text-muted-foreground">{t("home.noGames")}</p>;
  if (games.length === 0) return noGames || null;

  return (
    <>
      {noGames}
      <section className="@container space-y-4">
        <h2 className="text-lg font-semibold">{t("home.recentGamesTitle")}</h2>
        <ul className="grid grid-cols-3 gap-4 @xl:grid-cols-4 @3xl:grid-cols-6">
          {games.map((game, index) => {
            if ("pcId" in game)
              return (
                <PeerGameListItem
                  key={game.gameId}
                  className={rowClasses[index]}
                  game={game}
                  onOpen={(peerGame) => onOpenPeerGame?.(peerGame)}
                />
              );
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
    </>
  );
}
