import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsIndicator, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useGameData } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";
import { BoxVersions } from "../games/BoxVersions";
import { GameThumbnail } from "../games/GameThumbnail";
import { boxSnapshotErrorKey } from "../games/boxSnapshotProgress";
import { ArchiveSetup } from "./ArchiveSetup";
import { SnapshotHelp } from "./SnapshotHelp";

type BoxGame = {
  gameId: string;
  boxName: string;
  /** Set for a game in the archive. */
  boxId: string | null;
  title: string | null;
  /** What else a game not registered here is called. */
  otherTitles: string[];
  /** Whether its box is saved when its games end. */
  saved: boolean;
};
export type BoxArchive = { games: BoxGame[]; archivedGames: BoxGame[]; archiveError: string | null };
type Card = BoxGame & { archived: boolean };
export type ArchiveGroup = "saved" | "onThisPc" | "archived" | "notSaved";

/**
 * The games launched in Sandboxie boxes of their own and those in the archive: choosing one shows
 * the versions of its box.
 */
export function ArchiveFeature({
  archiveGroup,
  onSelectArchiveGroup,
  archiveGame,
  onSelectArchiveGame,
  onOpenGame,
  onOpenLaunchSettings,
}: {
  /** The group of games listed, or null for the first that has any. */
  archiveGroup: ArchiveGroup | null;
  onSelectArchiveGroup: (group: ArchiveGroup) => void;
  archiveGame: string | null;
  onSelectArchiveGame: (gameId: string | null) => void;
  onOpenGame: (gameId: string) => void;
  onOpenLaunchSettings: () => void;
}) {
  const { t } = useTranslation();
  const { data } = useGameData();
  const { sandboxie } = useSettingsSnapshot();
  // Without Sandboxie its games do not launch, and without the folder nothing can be saved.
  const needsSetup = sandboxie !== null && !(sandboxie.enabled && sandboxie.archiveFolder);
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
            archived: registered?.archived === true,
          };
        }),
        ...archive.archivedGames.map((game) => ({ ...game, archived: true })),
      ].sort((a, b) => (a.title ?? "").localeCompare(b.title ?? ""))
    : [];
  const selected = archiveGame === null ? undefined : cards.find((card) => card.gameId === archiveGame);
  // A game only in the archive has no details here until it is retrieved.
  const registered = archiveGame !== null && data?.gamesById.has(archiveGame) === true;
  // Without the snapshot folder it is not known which of the boxes here have versions.
  const savedUnknown = Boolean(archive?.archiveError);

  function groupOf(card: Card): ArchiveGroup {
    if (card.archived) return "archived";
    if (savedUnknown) return "onThisPc";
    return card.saved ? "saved" : "notSaved";
  }

  const names: ArchiveGroup[] = savedUnknown ? ["onThisPc", "archived"] : ["saved", "archived", "notSaved"];
  const groups = names.map((group) => ({ group, cards: cards.filter((card) => groupOf(card) === group) }));
  const shown =
    groups.find(({ group }) => group === archiveGroup) ?? groups.find(({ cards }) => cards.length > 0) ?? groups[0];

  const setup = needsSetup && (
    <ArchiveSetup
      sandboxieEnabled={sandboxie.enabled}
      folderSet={Boolean(sandboxie.archiveFolder)}
      hasVersions={cards.some((card) => card.saved)}
      onOpenLaunchSettings={onOpenLaunchSettings}
    />
  );

  return (
    <section className={`@container mx-auto w-full space-y-6 ${needsSetup ? "max-w-3xl" : "max-w-[1856px]"}`}>
      <div className="space-y-1">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-2xl font-semibold tracking-tight">{t("archive.title")}</h1>
          <SnapshotHelp />
        </div>
        {archiveGame === null && <p className="text-sm text-muted-foreground">{t("archive.description")}</p>}
      </div>
      {!needsSetup && loadError && (
        <p role="alert" className="text-sm text-destructive">
          {t(loadError)}
        </p>
      )}
      {!needsSetup && archive?.archiveError && (
        <p role="alert" className="text-sm text-destructive">
          {t(boxSnapshotErrorKey(archive.archiveError, "games.boxSnapshots.archiveLoadError"))}
        </p>
      )}
      {archiveGame !== null ? (
        <div className="space-y-4">
          <div className="flex flex-wrap gap-2">
            <Button type="button" variant="outline" size="sm" onClick={() => onSelectArchiveGame(null)}>
              <ArrowLeft aria-hidden="true" />
              {t("archive.back")}
            </Button>
            {registered && (
              <Button type="button" variant="outline" size="sm" onClick={() => onOpenGame(archiveGame)}>
                <Info aria-hidden="true" />
                {t("archive.openDetails")}
              </Button>
            )}
          </div>
          {needsSetup ? (
            setup
          ) : selected ? (
            <div className="flex flex-col gap-6 @3xl:flex-row">
              <div className="w-48 shrink-0 space-y-2">
                {registered ? (
                  <button
                    type="button"
                    className="block w-full rounded-md focus-visible:outline-2 focus-visible:outline-ring"
                    aria-label={t("games.openDetails", { title: selected.title ?? t("games.unknownTitle") })}
                    onClick={() => onOpenGame(selected.gameId)}
                  >
                    <Cover card={selected} />
                  </button>
                ) : (
                  <Cover card={selected} />
                )}
                <h2 className="break-words text-xl font-semibold">{selected.title ?? t("games.unknownTitle")}</h2>
              </div>
              <div className="min-w-0 max-w-3xl flex-1">
                <BoxVersions
                  key={selected.gameId}
                  gameId={selected.gameId}
                  boxName={selected.boxName}
                  boxId={selected.boxId}
                  onRenamed={() => void load()}
                />
              </div>
            </div>
          ) : (
            archive && <p className="text-sm text-muted-foreground">{t("archive.notInOwnBox")}</p>
          )}
        </div>
      ) : needsSetup ? (
        setup
      ) : (
        archive &&
        (cards.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t("archive.empty")}</p>
        ) : (
          <Tabs value={shown.group} onValueChange={(value) => onSelectArchiveGroup(value as ArchiveGroup)}>
            <TabsList variant="line" className="relative w-fit">
              {groups.map(({ group, cards }) => (
                <TabsTrigger key={group} value={group} className="flex-none px-3">
                  {t(`archive.groups.${group}.title`)}
                  <span className="rounded-full bg-muted px-2 text-xs text-muted-foreground tabular-nums">
                    {cards.length}
                  </span>
                </TabsTrigger>
              ))}
              <TabsIndicator />
            </TabsList>
            <TabsContent value={shown.group} className="space-y-4 pt-2">
              <p className="text-sm text-muted-foreground">{t(`archive.groups.${shown.group}.description`)}</p>
              {shown.cards.length === 0 && <p className="text-sm text-muted-foreground">{t("archive.emptyGroup")}</p>}
              <ul className="game-grid">
                {shown.cards.map((card) => (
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
                      <span className="block truncate text-xs text-muted-foreground" title={card.boxName}>
                        {card.boxName}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </TabsContent>
          </Tabs>
        ))
      )}
    </section>
  );
}

/** A game not registered here shows what the PC that has it put in the snapshot folder. */
function Cover({ card }: { card: Card }) {
  return <GameThumbnail gameId={card.gameId} revision="0" deferUntilVisible />;
}
