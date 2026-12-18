import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Select } from "@base-ui/react/select";
import { Switch } from "@base-ui/react/switch";
import { ArrowDown, ArrowUp, Check, ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { setUiSetting, useSettingsSnapshot } from "@/settings";
import { useGameData, type Game } from "@/gameData";
import { GameCover } from "./GameCover";
import type { InitialGameDetails } from "./GameDetailFeature";
import { showsRomanized, sortForLanguage } from "./gameLanguage";
import { prioritizeRunningGames, sortGames } from "./gameSorting";
import { PeerGameListItem } from "./PeerGameListItem";
import { usePeerGames, type PeerGame } from "./peerGames";
import { useRetainedRunningGames, useRunningGames } from "./runningGames";
import { visibleThumbnailCount } from "./thumbnailTargets";
import { setVisibleThumbnailTargets } from "./useThumbnailCache";

// Values of the PC filter that cannot be names of other PCs, which are the first labels of host names.
const ALL_PCS = " all";
const THIS_PC = " this";
// The PC chosen last, so that coming back from a game's details shows the same games.
let lastSelectedPc: string | null = null;

export function GamesFeature({
  onOpenGame,
  onOpenPeerGame,
  gameIds,
}: {
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
  /** Opens a game of another PC; left out where only this PC's games are shown, as with `gameIds`. */
  onOpenPeerGame?: (game: PeerGame) => void;
  gameIds?: ReadonlySet<string>;
}) {
  const { t, i18n } = useTranslation();
  const { values, saving } = useSettingsSnapshot();
  const { data, error } = useGameData();
  const state = useMemo(
    () =>
      data
        ? { status: "loaded" as const, games: data.games }
        : error
          ? { status: "error" as const, unsupported: error === "unsupported_platform" }
          : { status: "loading" as const },
    [data, error],
  );
  const peerGames = usePeerGames();
  const runningGames = useRunningGames();
  const retainedRunningGames = useRetainedRunningGames();
  const [sortSelection, setSortSelection] = useState(values.gameSort);
  const [sortReversed, setSortReversed] = useState(values.gameSortReversed);
  const [sortLocale, setSortLocale] = useState(i18n.resolvedLanguage ?? i18n.language);
  // The PC whose games are shown, by name, or all; offered only while other PCs' games are shown.
  const [selectedPc, setSelectedPc] = useState(lastSelectedPc);
  const [thumbnailRevisions, setThumbnailRevisions] = useState<Record<string, number>>({});
  const [thumbnailResync, setThumbnailResync] = useState(0);
  const gridRef = useRef<HTMLUListElement>(null);
  const onOpenGameRef = useRef(onOpenGame);
  const onOpenPeerGameRef = useRef(onOpenPeerGame);
  useEffect(() => {
    onOpenGameRef.current = onOpenGame;
    onOpenPeerGameRef.current = onOpenPeerGame;
  });
  // Stays the same across renders, so a game's card renders again only when the game itself changes.
  const openGame = useCallback((game: Game, running: boolean | undefined) => {
    onOpenGameRef.current(game.gameId, {
      title: game.title,
      executablePath: game.executablePath,
      linkedId: game.linkedId,
      initialRunning: running,
    });
  }, []);
  const openPeerGame = useCallback((game: PeerGame) => onOpenPeerGameRef.current?.(game), []);
  const furiganaDescriptionId = useId();
  const prioritizeRunningId = useId();

  const language = i18n.resolvedLanguage ?? i18n.language;
  const shownSort = sortForLanguage(sortSelection, language);
  const sortOptions = [
    { value: "recently_registered", label: t("games.sort.recentlyRegistered") },
    { value: "recently_played", label: t("games.sort.recentlyPlayed") },
    { value: "title_ascending", label: t("games.sort.titleAscending") },
    { value: "furigana", label: t("games.sort.furigana") },
    { value: "release_date_descending", label: t("games.sort.releaseDate") },
    { value: "total_playtime_descending", label: t("games.sort.totalPlaytime") },
  ].filter((option) => option.value !== "furigana" || !showsRomanized(language));

  useEffect(() => setSortSelection(values.gameSort), [values.gameSort]);
  useEffect(() => setSortReversed(values.gameSortReversed), [values.gameSortReversed]);

  const pcs = useMemo(
    () =>
      gameIds
        ? []
        : [...new Set([...peerGames.games.map((game) => game.pcName), ...peerGames.failedPcs])].sort((left, right) =>
            left.localeCompare(right),
          ),
    [gameIds, peerGames],
  );
  // A PC that is gone leaves all games shown.
  const pcFilter = selectedPc === THIS_PC || (selectedPc !== null && pcs.includes(selectedPc)) ? selectedPc : null;
  const pcOptions = [
    { value: ALL_PCS, label: t("games.pcFilter.all") },
    { value: THIS_PC, label: t("games.pcFilter.thisPc") },
    ...pcs.map((name) => ({ value: name, label: name })),
  ];

  const ascending = (sortSelection === "title_ascending" || sortSelection === "furigana") !== sortReversed;
  const sortSaving = Boolean(saving.gameSort || saving.gameSortReversed);

  const displayedGames = useMemo(() => {
    if (state.status !== "loaded") return [];
    // Other PCs' games join the list of all games, in the title for the language as this PC's are.
    const romanized = showsRomanized(language);
    const games: (Game | PeerGame)[] = gameIds
      ? state.games.filter((game) => gameIds.has(game.gameId))
      : [
          ...(pcFilter === null || pcFilter === THIS_PC ? state.games : []),
          ...peerGames.games
            .filter((game) => pcFilter === null || game.pcName === pcFilter)
            .map((game) => ({
              ...game,
              title: romanized && game.romanizedTitle ? game.romanizedTitle : game.title,
            })),
        ];
    const sorted = sortGames(
      games,
      sortForLanguage(sortSelection, sortLocale),
      sortLocale,
      sortReversed,
      i18n.getFixedT(sortLocale)("games.unknownTitle"),
    );
    if (!values.prioritizeRunningGames) return sorted;
    const running = new Set(retainedRunningGames);
    for (const game of peerGames.games) if (game.running) running.add(game.gameId);
    return prioritizeRunningGames(sorted, running);
  }, [
    gameIds,
    i18n,
    language,
    pcFilter,
    peerGames,
    retainedRunningGames,
    sortLocale,
    sortReversed,
    sortSelection,
    state,
    values.prioritizeRunningGames,
  ]);

  useEffect(() => {
    if (state.status !== "loaded") {
      if (gameIds) setVisibleThumbnailTargets([]);
      return;
    }
    if (displayedGames.length === 0) {
      setVisibleThumbnailTargets([]);
      return;
    }
    const grid = gridRef.current;
    if (!grid) return;
    function measure() {
      if (!grid || grid.getBoundingClientRect().width <= 0 || window.innerHeight <= 0) return;
      const tops = Array.from(grid.children, (element) => element.getBoundingClientRect().top + window.scrollY);
      const count = visibleThumbnailCount(tops, window.scrollY + window.innerHeight);
      setVisibleThumbnailTargets(
        displayedGames
          .slice(0, count)
          .filter((game) => !isPeerGame(game))
          .map((game) => game.gameId),
      );
    }
    let frame: number | undefined;
    function scheduleMeasure() {
      if (frame !== undefined) return;
      frame = window.requestAnimationFrame(() => {
        frame = undefined;
        measure();
      });
    }
    const observer = new ResizeObserver(measure);
    observer.observe(grid);
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", scheduleMeasure, { passive: true });
    measure();
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", scheduleMeasure);
      if (frame !== undefined) window.cancelAnimationFrame(frame);
    };
  }, [displayedGames, gameIds, state.status]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let failed = false;
    function disconnect(stop: UnlistenFn) {
      void Promise.resolve()
        .then(stop)
        .catch((error: unknown) => {
          console.error("Failed to unsubscribe from game list updates:", error);
        });
    }
    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          setThumbnailRevisions((current) => {
            const next = { ...current };
            for (const id of payload) next[id] = (next[id] ?? 0) + 1;
            return next;
          });
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        if (failed) setThumbnailResync((current) => current + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to thumbnail updates:", error);
        failed = true;
        retry = setTimeout(() => void connect(), 10_000);
      }
    }
    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) clearTimeout(retry);
      if (unlisten) disconnect(unlisten);
    };
  }, []);

  function handleSortChange(value: string) {
    if (
      value !== "recently_registered" &&
      value !== "recently_played" &&
      value !== "title_ascending" &&
      value !== "furigana" &&
      value !== "release_date_descending" &&
      value !== "total_playtime_descending"
    )
      return;
    setSortSelection(value);
    setSortReversed(false);
    setSortLocale(i18n.resolvedLanguage ?? i18n.language);
    void setUiSetting("gameSort", value).then((saved) => {
      if (!saved) {
        setSortSelection(values.gameSort);
        setSortReversed(values.gameSortReversed);
      }
    });
  }

  function handleDirectionChange() {
    const reversed = !sortReversed;
    setSortReversed(reversed);
    setSortLocale(i18n.resolvedLanguage ?? i18n.language);
    void setUiSetting("gameSortReversed", reversed).then((saved) => {
      if (!saved) setSortReversed(values.gameSortReversed);
    });
  }

  return (
    <section className="@container mx-auto w-full max-w-[1856px] space-y-6">
      {!gameIds && <h1 className="text-2xl font-semibold tracking-tight">{t("games.title")}</h1>}
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("games.loading")}
        </p>
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.unsupported ? "games.unsupportedPlatform" : "games.loadError")}
        </p>
      ) : displayedGames.length === 0 && pcFilter === null ? (
        <p className="text-sm text-muted-foreground">{t(gameIds ? "brands.noGames" : "games.empty")}</p>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-3 text-sm">
            <label htmlFor="games-sort">{t("games.sortBy")}</label>
            {!showsRomanized(language) && (
              <span id={furiganaDescriptionId} className="sr-only">
                {t("games.sort.furiganaDescription")}
              </span>
            )}
            <Select.Root
              value={shownSort}
              disabled={sortSaving}
              onValueChange={(value) => {
                if (value !== null) handleSortChange(value);
              }}
              items={sortOptions}
            >
              <Select.Trigger
                id="games-sort"
                className="flex h-10 min-w-48 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
              >
                <Select.Value />
                <Select.Icon>
                  <ChevronDown aria-hidden="true" className="size-4" />
                </Select.Icon>
              </Select.Trigger>
              <Select.Portal>
                <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
                  <Select.Popup className="min-w-48 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                    {sortOptions.map((option) => {
                      const item = (
                        <Select.Item
                          key={option.value}
                          value={option.value}
                          aria-describedby={option.value === "furigana" ? furiganaDescriptionId : undefined}
                          className="flex cursor-default items-center justify-between gap-2 rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent"
                        >
                          <Select.ItemText>{option.label}</Select.ItemText>
                          <Select.ItemIndicator>
                            <Check aria-hidden="true" className="size-4" />
                          </Select.ItemIndicator>
                        </Select.Item>
                      );
                      return option.value === "furigana" ? (
                        <Tooltip key={option.value}>
                          <TooltipTrigger render={item} />
                          <TooltipContent side="right" positionerClassName="pointer-events-none">
                            {t("games.sort.furiganaDescription")}
                          </TooltipContent>
                        </Tooltip>
                      ) : (
                        item
                      );
                    })}
                  </Select.Popup>
                </Select.Positioner>
              </Select.Portal>
            </Select.Root>
            <Button
              type="button"
              variant="outline"
              className="h-10"
              disabled={sortSaving}
              onClick={handleDirectionChange}
              aria-label={t(ascending ? "games.sort.switchToDescending" : "games.sort.switchToAscending")}
            >
              {ascending ? <ArrowUp aria-hidden="true" /> : <ArrowDown aria-hidden="true" />}
              {t(ascending ? "games.sort.ascending" : "games.sort.descending")}
            </Button>
            <div className="flex items-center gap-2">
              <Switch.Root
                id={prioritizeRunningId}
                checked={values.prioritizeRunningGames}
                disabled={Boolean(saving.prioritizeRunningGames)}
                onCheckedChange={(value) => void setUiSetting("prioritizeRunningGames", value)}
                className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary"
              >
                <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
              </Switch.Root>
              <label htmlFor={prioritizeRunningId} className="cursor-pointer text-sm font-medium">
                {t("games.prioritizeRunning")}
              </label>
            </div>
            {pcs.length > 0 && (
              <div className="ml-auto flex items-center gap-3">
                <label htmlFor="games-pc-filter">{t("games.pcFilter.label")}</label>
                <Select.Root
                  value={pcFilter ?? ALL_PCS}
                  onValueChange={(value) => {
                    lastSelectedPc = value === ALL_PCS ? null : value;
                    setSelectedPc(lastSelectedPc);
                  }}
                  items={pcOptions}
                >
                  <Select.Trigger
                    id="games-pc-filter"
                    className="flex h-10 min-w-36 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm"
                  >
                    <Select.Value />
                    <Select.Icon>
                      <ChevronDown aria-hidden="true" className="size-4" />
                    </Select.Icon>
                  </Select.Trigger>
                  <Select.Portal>
                    <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
                      <Select.Popup className="min-w-36 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                        {pcOptions.map((option) => (
                          <Select.Item
                            key={option.value}
                            value={option.value}
                            className="flex cursor-default items-center justify-between gap-2 rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent"
                          >
                            <Select.ItemText>{option.label}</Select.ItemText>
                            <Select.ItemIndicator>
                              <Check aria-hidden="true" className="size-4" />
                            </Select.ItemIndicator>
                          </Select.Item>
                        ))}
                      </Select.Popup>
                    </Select.Positioner>
                  </Select.Portal>
                </Select.Root>
              </div>
            )}
          </div>
          {displayedGames.length === 0 && (
            <p role="status" className="text-sm text-muted-foreground">
              {t("games.pcFilter.empty")}
            </p>
          )}
          <ul ref={gridRef} className="game-grid">
            {displayedGames.map((game) =>
              isPeerGame(game) ? (
                <PeerGameListItem key={game.gameId} game={game} onOpen={openPeerGame} />
              ) : (
                <GameListItem
                  key={game.gameId}
                  game={game}
                  running={runningGames.status === "loaded" ? runningGames.gameIds.has(game.gameId) : undefined}
                  revision={`${thumbnailResync}-${thumbnailRevisions[game.gameId] ?? 0}`}
                  onOpen={openGame}
                />
              ),
            )}
          </ul>
        </>
      )}
    </section>
  );
}

function isPeerGame(game: Game | PeerGame): game is PeerGame {
  return "pcId" in game;
}

const GameListItem = memo(function GameListItem({
  game,
  running,
  revision,
  onOpen,
}: {
  game: Game;
  running: boolean | undefined;
  revision: string;
  onOpen: (game: Game, running: boolean | undefined) => void;
}) {
  const { t } = useTranslation();
  const open = () => onOpen(game, running);
  return (
    <li>
      <GameCover gameId={game.gameId} title={game.title} revision={revision} running={running === true} onOpen={open} />
      <button
        type="button"
        className="mt-2 w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
        title={game.title ?? undefined}
        onClick={open}
      >
        <span className="line-clamp-2 break-words text-sm font-medium">{game.title ?? t("games.unknownTitle")}</span>
      </button>
    </li>
  );
});
