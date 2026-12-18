import { memo } from "react";
import { Monitor, Radio } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { PeerGame } from "./peerGames";
import { PeerGameBadges, PeerGameThumbnail } from "./PeerGameThumbnail";
import { usePeerGameStream } from "./usePeerGameStream";

/** A game on another PC, shown as this PC's games are: it opens its details, and its button the stream. */
export const PeerGameListItem = memo(function PeerGameListItem({
  game,
  onOpen,
  className,
}: {
  game: PeerGame;
  onOpen: (game: PeerGame) => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const stream = usePeerGameStream(game.gameId);
  const title = game.title ?? t("games.unknownTitle");

  return (
    <li className={className}>
      <div className="relative">
        <button
          type="button"
          className="block w-full rounded-md focus-visible:outline-2 focus-visible:outline-ring"
          aria-label={t("games.peer.openDetails", { title, pc: game.pcName })}
          onClick={() => onOpen(game)}
        >
          <PeerGameThumbnail game={game} />
        </button>
        <PeerGameBadges game={game} />
        <span className="pointer-events-none absolute bottom-2 left-2 flex max-w-[calc(100%-3.75rem)] items-center gap-1 rounded-md bg-black/80 px-2 py-1 text-xs font-medium text-white">
          <Monitor aria-hidden="true" className="size-3 shrink-0" />
          <span className="truncate">{game.pcName}</span>
        </span>
        <Button
          type="button"
          variant="outline"
          size="icon"
          className="absolute right-2 bottom-2 dark:bg-background dark:hover:bg-muted"
          disabled={stream.busy}
          onClick={() => void stream.open()}
          aria-label={t("games.peer.play", { title, pc: game.pcName })}
          title={t("games.peer.playLabel")}
        >
          <Radio aria-hidden="true" />
        </Button>
      </div>
      <button
        type="button"
        className="mt-2 w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
        title={title}
        onClick={() => onOpen(game)}
      >
        <span className="line-clamp-2 break-words text-sm font-medium">{title}</span>
      </button>
      {game.running === null && !game.streaming && (
        <p role="status" className="break-words text-sm text-muted-foreground">
          {t("games.peer.unknown")}
        </p>
      )}
      {stream.error && (
        <p role="alert" className="mt-1 break-words text-sm text-destructive">
          {t("games.peer.openError")}
        </p>
      )}
    </li>
  );
});
