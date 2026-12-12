import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ImageOff, Monitor, Radio } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ThumbnailSource } from "@/settings";
import { GameRunningBadge } from "./GameRunningBadge";
import type { PeerGame } from "./peerGames";
import { thumbnailDisplay } from "./thumbnailDisplay";

type PeerThumbnail = { data: string; source: ThumbnailSource | null; wide: boolean };

// Each thumbnail is read once while Primula runs: reading it goes to the other PC.
const thumbnails = new Map<string, Promise<PeerThumbnail | null>>();

function loadThumbnail(game: PeerGame): Promise<PeerThumbnail | null> {
  let thumbnail = thumbnails.get(game.gameId);
  if (!thumbnail) {
    thumbnail = invoke<{ image?: PeerThumbnail | null }>("get_peer_thumbnail", {
      pcId: game.pcId,
      gameId: game.peerGameId,
    })
      .then((result) => result.image ?? null)
      .catch((reason: unknown) => {
        console.error("Failed to load the thumbnail of a game on another PC:", reason);
        thumbnails.delete(game.gameId);
        return null;
      });
    thumbnails.set(game.gameId, thumbnail);
  }
  return thumbnail;
}

function PeerGameThumbnail({ game }: { game: PeerGame }) {
  const element = useRef<HTMLDivElement>(null);
  const [image, setImage] = useState<PeerThumbnail | null>(null);

  useEffect(() => {
    if (!element.current) return;
    let active = true;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        observer.disconnect();
        void loadThumbnail(game).then((thumbnail) => {
          if (active) setImage(thumbnail);
        });
      },
      { rootMargin: "300px" },
    );
    observer.observe(element.current);
    return () => {
      active = false;
      observer.disconnect();
    };
  }, [game]);

  const display = image && thumbnailDisplay(image.source, image.wide);
  return (
    <div
      ref={element}
      className="relative flex aspect-2/3 items-center justify-center overflow-hidden rounded-md bg-muted"
    >
      {image ? (
        <img
          src={image.data}
          alt=""
          className={
            display === "cover"
              ? "h-full w-full scale-105 object-cover"
              : display === "icon"
                ? "max-h-32 max-w-32"
                : `rounded-md ${image.wide ? "h-auto w-full" : "h-full w-auto max-w-none"}`
          }
        />
      ) : (
        <ImageOff aria-hidden="true" className="size-8 text-muted-foreground" />
      )}
    </div>
  );
}

/** A game on another PC, which opens in the remote of this PC to be played through its stream. */
export const PeerGameListItem = memo(function PeerGameListItem({ game }: { game: PeerGame }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const title = game.title ?? t("games.unknownTitle");

  async function open() {
    setBusy(true);
    setError(false);
    try {
      await invoke("open_remote_game", { gameId: game.gameId, name: t("games.peer.deviceName") });
    } catch (reason) {
      console.error("Failed to open a game on another PC:", reason);
      setError(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <li>
      <div className="relative">
        <button
          type="button"
          className="block w-full rounded-md focus-visible:outline-2 focus-visible:outline-ring"
          disabled={busy}
          aria-label={t("games.peer.play", { title, pc: game.pcName })}
          onClick={() => void open()}
        >
          <PeerGameThumbnail game={game} />
        </button>
        {game.streaming ? (
          <span className="pointer-events-none absolute top-2 left-2 flex items-center gap-1 rounded-md bg-black/80 px-2 py-1 text-xs font-medium text-white">
            <Radio aria-hidden="true" className="size-3 text-red-400" />
            {t("games.peer.streaming")}
          </span>
        ) : (
          game.running && <GameRunningBadge />
        )}
        <span className="pointer-events-none absolute bottom-2 left-2 flex max-w-[calc(100%-1rem)] items-center gap-1 rounded-md bg-black/80 px-2 py-1 text-xs font-medium text-white">
          <Monitor aria-hidden="true" className="size-3 shrink-0" />
          <span className="truncate">{game.pcName}</span>
        </span>
      </div>
      <button
        type="button"
        className="mt-2 w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
        disabled={busy}
        onClick={() => void open()}
      >
        <span className="line-clamp-3 break-words font-medium">{title}</span>
      </button>
      {error && (
        <p role="alert" className="mt-1 break-words text-sm text-destructive">
          {t("games.peer.openError")}
        </p>
      )}
    </li>
  );
});
