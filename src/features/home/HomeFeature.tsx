import type { InitialGameDetails } from "../games/GameDetailFeature";
import type { PeerGame } from "../games/peerGames";
import { useThumbnailRevisions } from "../games/useThumbnailRevisions";
import { AddGame } from "./AddGame";
import { ProvisionalGames } from "./ProvisionalGames";
import { RecentGames } from "./RecentGames";
import { RunningGames } from "./RunningGames";

export function HomeFeature({
  onOpenGame,
  onOpenPeerGame,
}: {
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
  onOpenPeerGame?: (game: PeerGame) => void;
}) {
  const thumbnailRevision = useThumbnailRevisions();

  return (
    <section className="mx-auto w-full max-w-5xl space-y-6">
      <AddGame />
      <RunningGames thumbnailRevision={thumbnailRevision} onOpenGame={onOpenGame} />
      <ProvisionalGames />
      <RecentGames thumbnailRevision={thumbnailRevision} onOpenGame={onOpenGame} onOpenPeerGame={onOpenPeerGame} />
    </section>
  );
}
