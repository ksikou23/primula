import { useEffect, useId, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Select } from "@base-ui/react/select";
import { Switch } from "@base-ui/react/switch";
import { ArrowDown, ArrowUp, Check, ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { setUiSetting, useSettingsSnapshot } from "@/settings";
import { GameCover } from "./GameCover";
import type { GameDetails } from "./GameDetailFeature";
import { prioritizeRunningGames, sortGames } from "./gameSorting";
import { useRetainedRunningGames, watchRunningGames, type RunningGamesStatus } from "./runningGames";
import { visibleThumbnailCount } from "./thumbnailTargets";
import { setVisibleThumbnailTargets } from "./useThumbnailCache";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

type Game = {
  gameId: string;
  title: string | null;
  executablePath: string;
  linkedId: number | null;
  furigana: string | null;
  releaseDate: string | null;
  lastPlayedAt: string | null;
  totalPlaytimeSeconds: number;
};

type GamesState =
  | { status: "loading" }
  | { status: "error"; unsupported: boolean }
  | { status: "loaded"; games: Game[] };

export function GamesFeature({ onOpenGame, gameIds }: {
  onOpenGame: (gameId: string, initialGame?: GameDetails) => void;
  gameIds?: ReadonlySet<string>;
}) {
  const { t, i18n } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const { values, saving } = useSettingsSnapshot();
  const [state, setState] = useState<GamesState>({ status: "loading" });
  const [runningGames, setRunningGames] = useState<RunningGamesStatus>({ status: "loading" });
  const retainedRunningGames = useRetainedRunningGames();
  const [sortSelection, setSortSelection] = useState(values.gameSort);
  const [sortReversed, setSortReversed] = useState(values.gameSortReversed);
  const [sortLocale, setSortLocale] = useState(i18n.resolvedLanguage ?? i18n.language);
  const [thumbnailRevisions, setThumbnailRevisions] = useState<Record<string, number>>({});
  const [thumbnailResync, setThumbnailResync] = useState(0);
  const [listenerReady, setListenerReady] = useState(false);
  const refreshGamesRef = useRef<() => void>(() => {});
  const gridRef = useRef<HTMLUListElement>(null);
  const furiganaDescriptionId = useId();
  const prioritizeRunningId = useId();

  const sortOptions = [
    { value: "recently_registered", label: t("games.sort.recentlyRegistered") },
    { value: "recently_played", label: t("games.sort.recentlyPlayed") },
    { value: "title_ascending", label: t("games.sort.titleAscending") },
    { value: "furigana", label: t("games.sort.furigana") },
    { value: "release_date_descending", label: t("games.sort.releaseDate") },
    { value: "total_playtime_descending", label: t("games.sort.totalPlaytime") },
  ];

  useEffect(() => setSortSelection(values.gameSort), [values.gameSort]);
  useEffect(() => setSortReversed(values.gameSortReversed), [values.gameSortReversed]);

  useEffect(() => watchRunningGames(setRunningGames), []);

  const ascending = (sortSelection === "title_ascending" || sortSelection === "furigana") !== sortReversed;
  const sortSaving = Boolean(saving.gameSort || saving.gameSortReversed);

  const displayedGames = useMemo(
    () => {
      if (state.status !== "loaded") return [];
      const games = gameIds ? state.games.filter((game) => gameIds.has(game.gameId)) : state.games;
      const sorted = sortGames(games, sortSelection, sortLocale, sortReversed, i18n.getFixedT(sortLocale)("games.unknownTitle"));
      return values.prioritizeRunningGames ? prioritizeRunningGames(sorted, retainedRunningGames) : sorted;
    },
    [gameIds, i18n, retainedRunningGames, sortLocale, sortReversed, sortSelection, state, values.prioritizeRunningGames],
  );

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
      const count = visibleThumbnailCount(tops, window.innerHeight);
      setVisibleThumbnailTargets(displayedGames.slice(0, count).map((game) => game.gameId));
    }
    const observer = new ResizeObserver(measure);
    observer.observe(grid);
    window.addEventListener("resize", measure);
    measure();
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [displayedGames, gameIds, state.status]);

  useEffect(() => {
    let cancelled = false;
    let requestId = 0;
    let unlisten: UnlistenFn | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let failed = false;
    function disconnect(stop: UnlistenFn) {
      void Promise.resolve().then(stop).catch((error: unknown) => {
        console.error("Failed to unsubscribe from game list updates:", error);
      });
    }
    function loadGames() {
      const currentRequest = ++requestId;
      invoke<Game[]>("list_games")
        .then((games) => {
          if (!cancelled && currentRequest === requestId) setState({ status: "loaded", games });
        })
        .catch((error: unknown) => {
          if (!cancelled && currentRequest === requestId) {
            if (error !== "unsupported_platform") console.error("Failed to retrieve games:", error);
            setState({ status: "error", unsupported: error === "unsupported_platform" });
          }
        });
    }
    refreshGamesRef.current = loadGames;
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
      if (!cancelled) setListenerReady(true);
    }
    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) clearTimeout(retry);
      if (unlisten) disconnect(unlisten);
      refreshGamesRef.current = () => {};
    };
  }, []);

  useEffect(() => {
    if (listenerReady && titleChanges.initialized && !sortSaving) {
      refreshGamesRef.current();
    }
  }, [listenerReady, sortSaving, titleChanges.initialized, titleChanges.revision]);

  function handleSortChange(value: string) {
    if (
      value !== "recently_registered" &&
      value !== "recently_played" &&
      value !== "title_ascending" &&
      value !== "furigana" &&
      value !== "release_date_descending" &&
      value !== "total_playtime_descending"
    ) return;
    setSortSelection(value);
    setSortReversed(false);
    setSortLocale(i18n.resolvedLanguage ?? i18n.language);
    refreshGamesRef.current();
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
    refreshGamesRef.current();
    void setUiSetting("gameSortReversed", reversed).then((saved) => {
      if (!saved) setSortReversed(values.gameSortReversed);
    });
  }

  return (
    <section className="@container mx-auto w-full max-w-[1856px] space-y-6">
      {!gameIds && <h1 className="text-2xl font-semibold tracking-tight">{t("games.title")}</h1>}
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">{t("games.loading")}</p>
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.unsupported ? "games.unsupportedPlatform" : "games.loadError")}
        </p>
      ) : displayedGames.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t(gameIds ? "brands.noGames" : "games.empty")}</p>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-3 text-sm">
            <label htmlFor="games-sort">{t("games.sortBy")}</label>
            <span id={furiganaDescriptionId} className="sr-only">{t("games.sort.furiganaDescription")}</span>
            <Select.Root
              value={sortSelection}
              disabled={sortSaving}
              onValueChange={(value) => { if (value !== null) handleSortChange(value); }}
              items={sortOptions}
            >
              <Select.Trigger id="games-sort" className="flex h-10 min-w-48 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50">
                <Select.Value />
                <Select.Icon><ChevronDown aria-hidden="true" className="size-4" /></Select.Icon>
              </Select.Trigger>
              <Select.Portal>
                <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
                  <Select.Popup className="min-w-48 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                    {sortOptions.map((option) => {
                      const item = (
                        <Select.Item key={option.value} value={option.value}
                          aria-describedby={option.value === "furigana" ? furiganaDescriptionId : undefined}
                          className="flex cursor-default items-center justify-between gap-2 rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent">
                          <Select.ItemText>{option.label}</Select.ItemText>
                          <Select.ItemIndicator><Check aria-hidden="true" className="size-4" /></Select.ItemIndicator>
                        </Select.Item>
                      );
                      return option.value === "furigana" ? (
                        <Tooltip key={option.value}>
                          <TooltipTrigger render={item} />
                          <TooltipContent side="right" positionerClassName="pointer-events-none">{t("games.sort.furiganaDescription")}</TooltipContent>
                        </Tooltip>
                      ) : item;
                    })}
                  </Select.Popup>
                </Select.Positioner>
              </Select.Portal>
            </Select.Root>
            <Button type="button" variant="outline" className="h-10" disabled={sortSaving}
              onClick={handleDirectionChange}
              aria-label={t(ascending ? "games.sort.switchToDescending" : "games.sort.switchToAscending")}>
              {ascending ? <ArrowUp aria-hidden="true" /> : <ArrowDown aria-hidden="true" />}
              {t(ascending ? "games.sort.ascending" : "games.sort.descending")}
            </Button>
            <div className="flex items-center gap-2">
              <Switch.Root id={prioritizeRunningId} checked={values.prioritizeRunningGames}
                disabled={Boolean(saving.prioritizeRunningGames)}
                onCheckedChange={(value) => void setUiSetting("prioritizeRunningGames", value)}
                className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary">
                <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
              </Switch.Root>
              <label htmlFor={prioritizeRunningId} className="cursor-pointer text-sm font-medium">{t("games.prioritizeRunning")}</label>
            </div>
          </div>
          <ul ref={gridRef} className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 @[1384px]:grid-cols-6 @[1616px]:grid-cols-7 @[1848px]:grid-cols-8">
            {displayedGames.map((game) => (
              <li key={game.gameId}>
                <GameCover gameId={game.gameId} title={game.title}
                  revision={`${thumbnailResync}-${thumbnailRevisions[game.gameId] ?? 0}`}
                  running={runningGames.status === "loaded" && runningGames.gameIds.has(game.gameId)}
                  onOpen={() => onOpenGame(game.gameId, {
                    title: game.title, executablePath: game.executablePath, linkedId: game.linkedId,
                  })} />
                <button type="button" className="mt-2 w-full rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
                  onClick={() => onOpenGame(game.gameId, {
                    title: game.title, executablePath: game.executablePath, linkedId: game.linkedId,
                  })}>
                  <span className="line-clamp-3 break-words font-medium">{game.title ?? t("games.unknownTitle")}</span>
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
