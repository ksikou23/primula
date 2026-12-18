import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, ImageOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useGameData } from "@/gameData";
import { BoxVersions } from "../games/BoxVersions";
import { GameThumbnail } from "../games/GameThumbnail";
import { boxSnapshotErrorKey } from "../games/boxSnapshotProgress";

type BoxGame = { gameId: string; boxName: string; title: string | null };
type BoxArchive = { games: BoxGame[]; archivedGames: BoxGame[]; archiveError: string | null };
type Card = BoxGame & { registered: boolean; archived: boolean };

/**
 * The games launched in Sandboxie boxes of their own and those in the archive: choosing one shows
 * the versions of its box.
 */
export function ArchiveFeature({
  archiveGame,
  onSelectArchiveGame,
}: {
  archiveGame: string | null;
  onSelectArchiveGame: (gameId: string | null) => void;
}) {
  const { t } = useTranslation();
  const { data } = useGameData();
  const [archive, setArchive] = useState<BoxArchive | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  async function load() {
    try {
      setArchive(await invoke<BoxArchive>("list_box_archive"));
      setLoadError(null);
    } catch (reason) {
      console.error("Failed to load the box archive:", reason);
      setLoadError(boxSnapshotErrorKey(reason, "archive.loadError"));
    }
  }

  useEffect(() => {
    void load();
  }, [archiveGame]);

  const cards: Card[] = archive
    ? [
        ...archive.games.map((game) => {
          const registered = data?.gamesById.get(game.gameId);
          return {
            ...game,
            title: registered?.title ?? null,
            registered: true,
            archived: registered?.archived === true,
          };
        }),
        ...archive.archivedGames.map((game) => ({ ...game, registered: false, archived: true })),
      ].sort((a, b) => (a.title ?? "").localeCompare(b.title ?? ""))
    : [];
  const selected = archiveGame === null ? undefined : cards.find((card) => card.gameId === archiveGame);

  return (
    <section className="@container mx-auto w-full max-w-[1856px] space-y-6">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{t("archive.title")}</h1>
        <p className="text-sm text-muted-foreground">{t("archive.description")}</p>
      </div>
      {loadError && (
        <p role="alert" className="text-sm text-destructive">
          {t(loadError)}
        </p>
      )}
      {archive?.archiveError && (
        <p role="alert" className="text-sm text-destructive">
          {t(boxSnapshotErrorKey(archive.archiveError, "games.boxSnapshots.archiveLoadError"))}
        </p>
      )}
      {archiveGame !== null ? (
        <div className="space-y-4">
          <Button type="button" variant="outline" size="sm" onClick={() => onSelectArchiveGame(null)}>
            <ArrowLeft aria-hidden="true" />
            {t("archive.back")}
          </Button>
          {selected ? (
            <div className="flex flex-col gap-6 @3xl:flex-row">
              <div className="w-48 shrink-0 space-y-2">
                <Cover card={selected} />
                <h2 className="break-words text-xl font-semibold">{selected.title ?? t("games.unknownTitle")}</h2>
              </div>
              <div className="min-w-0 max-w-3xl flex-1">
                <BoxVersions key={selected.gameId} gameId={selected.gameId} boxName={selected.boxName} />
              </div>
            </div>
          ) : (
            archive && <p className="text-sm text-muted-foreground">{t("archive.notInOwnBox")}</p>
          )}
        </div>
      ) : (
        archive &&
        (cards.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t("archive.empty")}</p>
        ) : (
          <ul className="game-grid">
            {cards.map((card) => (
              <li key={card.gameId}>
                <button
                  type="button"
                  className="block w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
                  onClick={() => onSelectArchiveGame(card.gameId)}
                >
                  <Cover card={card} />
                  <span className="mt-2 line-clamp-2 break-words text-sm font-medium">
                    {card.title ?? t("games.unknownTitle")}
                  </span>
                  <span className="text-xs text-muted-foreground">
                    {card.archived ? t("archive.archived") : t("archive.onThisPc")}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        ))
      )}
    </section>
  );
}

function Cover({ card }: { card: Card }) {
  return card.registered ? (
    <GameThumbnail gameId={card.gameId} revision="0" deferUntilVisible />
  ) : (
    <div className="flex aspect-2/3 items-center justify-center rounded-md bg-muted">
      <ImageOff aria-hidden="true" className="size-8 text-muted-foreground" />
    </div>
  );
}
