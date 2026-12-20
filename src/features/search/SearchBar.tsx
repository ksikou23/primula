import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Monitor, Search, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { Game, GameData } from "../../gameData";
import type { BoxArchive } from "../archive/ArchiveFeature";
import { brandKey } from "../brands/brands";
import { usePeerGames, type PeerGame } from "../games/peerGames";
import { japaneseReading } from "./japaneseReading";
import { buildSearchIndex, peerSearchCandidate, searchIndex, type SearchCandidate } from "./searchIndex";

type SearchBarProps = {
  data: GameData | null;
  dataError: boolean;
  onOpenGame: (game: Game) => void;
  onOpenBrand: (key: string) => void;
  /** Opens the versions of a game in the archive that is not registered on this PC. */
  onOpenArchivedGame: (gameId: string) => void;
  onOpenPeerGame: (game: PeerGame) => void;
};

export function SearchBar({
  data,
  dataError,
  onOpenGame,
  onOpenBrand,
  onOpenArchivedGame,
  onOpenPeerGame,
}: SearchBarProps) {
  const { t, i18n } = useTranslation();
  const wrapperRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const listboxId = useId();
  const [query, setQuery] = useState("");
  const [candidates, setCandidates] = useState<SearchCandidate[]>([]);
  const [indexing, setIndexing] = useState(false);
  const [indexError, setIndexError] = useState(false);
  const [readingError, setReadingError] = useState(false);
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const [focused, setFocused] = useState(false);
  // Other PCs are only asked for their games while a search may be made.
  const { games: peerGames } = usePeerGames(focused);
  const peerCandidates = useMemo(() => peerGames.map(peerSearchCandidate), [peerGames]);
  const dataRef = useRef(data);
  dataRef.current = data;
  // Only the names and readings are indexed, so saved playtime and other changes do not build the index again.
  const indexKey = useMemo(
    () =>
      data &&
      JSON.stringify([
        data.games.map((game) => [game.gameId, game.title, game.furigana, game.vndbAliases]),
        data.brands.brands.map((brand) => [brand.kind, brand.id, brand.name, brand.furigana]),
        data.brands.games.map((game) => game.effective && brandKey(game.effective)),
      ]),
    [data],
  );

  useEffect(() => {
    let cancelled = false;
    const data = dataRef.current;
    if (!indexKey || !data) {
      setCandidates([]);
      setIndexing(false);
      setIndexError(false);
      setReadingError(false);
      return;
    }

    setIndexing(true);
    setIndexError(false);
    setReadingError(false);
    void buildSearchIndex(data, japaneseReading)
      .then((result) => {
        if (cancelled) return;
        setCandidates(result.candidates);
        setReadingError(result.readingError);
        const games = result.candidates.flatMap((candidate) =>
          candidate.kind === "game" ? [{ gameId: candidate.id, terms: candidate.terms }] : [],
        );
        invoke("set_remote_search_terms", { games }).catch((error: unknown) => {
          console.error("Failed to share search readings with remote play:", error);
        });
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        console.error("Failed to build the search index:", error);
        setCandidates([]);
        setIndexError(true);
      })
      .finally(() => {
        if (!cancelled) setIndexing(false);
      });

    return () => {
      cancelled = true;
    };
  }, [indexKey]);

  const [archivedCandidates, setArchivedCandidates] = useState<SearchCandidate[]>([]);
  const archivedKey = useRef("[]");

  /** The archive may be changed by other PCs, so it is read again each time a search begins. */
  async function loadArchivedGames() {
    try {
      const archive = await invoke<BoxArchive | undefined>("list_box_archive");
      // What was read last is kept while the snapshot folder is out of reach.
      if (!archive || archive.archiveError) return;
      const key = JSON.stringify(archive.archivedGames.map((game) => [game.gameId, game.title, game.otherTitles]));
      if (key === archivedKey.current) return;
      archivedKey.current = key;
      const games = archive.archivedGames.map((game) => ({
        gameId: game.gameId,
        title: game.title,
        executablePath: "",
        linkedId: null,
        furigana: null,
        vndbAliases: game.otherTitles,
        releaseDate: null,
        lastPlayedAt: null,
        totalPlaytimeSeconds: 0,
      }));
      const { candidates } = await buildSearchIndex({ games, brands: { brands: [], games: [] } }, japaneseReading);
      if (key !== archivedKey.current) return;
      setArchivedCandidates(candidates.map(({ id, title, terms }) => ({ kind: "archived", id, title, terms })));
    } catch (error) {
      console.error("Failed to load the archived games to search:", error);
    }
  }

  useEffect(() => {
    function closeOnOutsidePointer(event: PointerEvent) {
      if (!wrapperRef.current?.contains(event.target as Node)) setOpen(false);
    }
    document.addEventListener("pointerdown", closeOnOutsidePointer);
    return () => document.removeEventListener("pointerdown", closeOnOutsidePointer);
  }, []);

  useEffect(() => {
    function focusSearch(event: globalThis.KeyboardEvent) {
      const key = event.key.toLowerCase();
      if ((key !== "k" && key !== "f") || !event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return;
      // Also keeps the web view from opening its own search for text on the page.
      event.preventDefault();
      // A dialog keeps the focus to itself.
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      inputRef.current?.focus();
      inputRef.current?.select();
    }
    window.addEventListener("keydown", focusSearch);
    return () => window.removeEventListener("keydown", focusSearch);
  }, []);

  const results = useMemo(() => {
    const registered = new Set(data?.games.map((game) => game.gameId));
    const all = [
      ...candidates,
      ...peerCandidates,
      ...archivedCandidates.filter((candidate) => !registered.has(candidate.id)),
    ];
    return searchIndex(all, query, i18n.resolvedLanguage ?? i18n.language);
  }, [candidates, peerCandidates, archivedCandidates, data, i18n.language, i18n.resolvedLanguage, query]);
  const showResults = open && query.trim().length > 0;

  function choose(candidate: SearchCandidate) {
    setOpen(false);
    setQuery("");
    inputRef.current?.blur();
    // The index keeps the game as it was when built, so the current details are opened.
    if (candidate.kind === "game")
      onOpenGame(dataRef.current?.games.find((game) => game.gameId === candidate.id) ?? candidate.game);
    else if (candidate.kind === "peer") onOpenPeerGame(candidate.game);
    else if (candidate.kind === "archived") onOpenArchivedGame(candidate.id);
    else onOpenBrand(candidate.brandKey);
  }

  function moveActive(index: number) {
    setActiveIndex(index);
    document.getElementById(`${listboxId}-${index}`)?.scrollIntoView({ block: "nearest" });
  }

  function handleKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      setOpen(false);
      return;
    }
    if (event.key === "ArrowDown" && showResults && results.length > 0) {
      event.preventDefault();
      moveActive((activeIndex + 1) % results.length);
    } else if (event.key === "ArrowUp" && showResults && results.length > 0) {
      event.preventDefault();
      moveActive((activeIndex - 1 + results.length) % results.length);
    } else if (event.key === "Enter" && showResults && results[activeIndex]) {
      event.preventDefault();
      choose(results[activeIndex]);
    }
  }

  function displayTitle(candidate: SearchCandidate) {
    if (candidate.title?.trim()) return candidate.title;
    return t(candidate.kind === "brand" ? "brands.unknownName" : "games.unknownTitle");
  }

  return (
    <div className="sticky top-0 z-30 -mx-10 -mt-8 mb-6 bg-background/95 px-10 pb-3 pt-4 backdrop-blur">
      <div ref={wrapperRef} className="relative mx-auto w-full max-w-[1856px]">
        <label htmlFor="global-search" className="sr-only">
          {t("search.label")}
        </label>
        <Search
          aria-hidden="true"
          className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          ref={inputRef}
          id="global-search"
          role="combobox"
          aria-label={t("search.label")}
          aria-autocomplete="list"
          aria-expanded={showResults}
          aria-controls={showResults ? listboxId : undefined}
          aria-activedescendant={showResults && results[activeIndex] ? `${listboxId}-${activeIndex}` : undefined}
          aria-keyshortcuts="Control+K Control+F"
          autoComplete="off"
          placeholder={t("search.placeholder")}
          value={query}
          onFocus={() => {
            setFocused(true);
            setOpen(true);
            void loadArchivedGames();
          }}
          onBlur={() => setFocused(false)}
          onChange={(event) => {
            setQuery(event.currentTarget.value);
            setActiveIndex(0);
            setOpen(true);
          }}
          onKeyDown={handleKeyDown}
          className="h-10 pl-10 pr-10"
        />
        {!query && !focused && (
          <kbd
            aria-hidden="true"
            className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 rounded border bg-muted px-1.5 font-sans text-xs text-muted-foreground"
          >
            Ctrl+K
          </kbd>
        )}
        {query && (
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={t("search.clear")}
            className="absolute right-1 top-1/2 size-8 -translate-y-1/2"
            onClick={() => {
              setQuery("");
              setOpen(false);
              inputRef.current?.focus();
            }}
          >
            <X aria-hidden="true" />
          </Button>
        )}

        {showResults && (
          <div
            id={listboxId}
            role="listbox"
            aria-label={t("search.results")}
            className="absolute inset-x-0 top-full z-50 mt-1 max-h-[min(60vh,24rem)] overflow-y-auto rounded-md border bg-popover p-1 text-popover-foreground shadow-md"
          >
            {dataError || indexError ? (
              <p role="alert" className="px-3 py-2 text-sm text-destructive">
                {t("search.unavailable")}
              </p>
            ) : !data || indexing ? (
              <p role="status" className="px-3 py-2 text-sm text-muted-foreground">
                {t("search.indexing")}
              </p>
            ) : results.length === 0 ? (
              <p role="status" className="px-3 py-2 text-sm text-muted-foreground">
                {t("search.noResults")}
              </p>
            ) : (
              results.map((candidate, index) => (
                <button
                  key={`${candidate.kind}:${candidate.id}`}
                  id={`${listboxId}-${index}`}
                  type="button"
                  role="option"
                  aria-selected={index === activeIndex}
                  onMouseDown={(event) => event.preventDefault()}
                  onMouseEnter={() => setActiveIndex(index)}
                  onClick={() => choose(candidate)}
                  className="flex w-full items-center justify-between gap-3 rounded-sm px-3 py-2 text-left text-sm outline-none hover:bg-accent aria-selected:bg-accent"
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span className="truncate">{displayTitle(candidate)}</span>
                    {candidate.kind === "peer" && (
                      <span className="flex max-w-[40%] shrink-0 items-center gap-1 text-xs text-muted-foreground">
                        <Monitor aria-hidden="true" className="size-3 shrink-0" />
                        <span className="truncate">{candidate.game.pcName}</span>
                      </span>
                    )}
                  </span>
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {t(`search.${candidate.kind === "peer" ? "game" : candidate.kind}`)}
                  </span>
                </button>
              ))
            )}
          </div>
        )}
        {readingError && (
          <p role="alert" className="mt-2 text-sm text-destructive">
            {t("search.readingError")}
          </p>
        )}
      </div>
    </div>
  );
}
