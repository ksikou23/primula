import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, ArrowUp, Monitor, Power, RefreshCw, Search, X } from "lucide-react";
import type { GameSort, ThumbnailSource } from "../../settings";
import { showsRomanized, sortForLanguage } from "../games/gameLanguage";
import { prioritizeRunningGames, sortGames } from "../games/gameSorting";
import { thumbnailDisplay } from "../games/thumbnailDisplay";
import { normalizeSearchText, searchIndex, type SearchTerm } from "../search/searchIndex";
import type { StreamQuality } from "./deviceSettings";
import { post, remoteTitle } from "./sessionApi";
import { readStoredThumbnail, removeStoredThumbnail, retainStoredThumbnails, storeThumbnail } from "./thumbnailStore";
import { useModalDialog } from "./useModalDialog";

type Game = {
  gameId: string;
  title: string | null;
  furigana: string | null;
  releaseDate: string | null;
  lastPlayedAt: string | null;
  totalPlaytimeSeconds: number;
  running: boolean | null;
  searchTerms: SearchTerm[] | null;
  /** The PC the game is on, when this PC lists other PCs' games as their hub. */
  pc: { name: string } | null;
  /** How many screenshots its PC has of it, which a PC from before screenshots does not tell. */
  screenshotCount: number;
};
type GamePage = {
  games: Game[];
  more: boolean;
  streamGameId: string | null;
  /** The other PC whose games come next, once this page ends a PC's games. */
  nextSource: string | null;
  /** The name of the other PC this page is from, when it did not answer. */
  failedPc: string | null;
};
type GameStatus = {
  runningGameIds: Set<string>;
  uncertainGameIds: Set<string>;
  incomplete: boolean;
  streamGameId: string | null;
};
type Thumbnail = {
  data: string;
  source: ThumbnailSource | null;
  wide: boolean;
  /** Names this image, to ask the PC whether it changed. Older PCs do not send it. */
  version?: string | null;
};
type SortPreferences = { sort: GameSort; reversed: boolean };
const WINDOW_WAIT_MS = 60_000;
const WINDOW_RETRY_MS = 1_000;
const STREAM_START_RETRIES = 3;
const REQUEST_TIMEOUT_MS = 12_000;
const REMINDER_POLL_MS = 1_000;
const STATUS_INTERVAL_MS = 5_000;
const FAILED_PCS_RETRY_MS = 15_000;
const MAX_GAME_PAGES = 1_000;
const SORT_STORAGE_KEY = "primula.remote.gameSort";
const SORTS: readonly GameSort[] = [
  "recently_registered",
  "recently_played",
  "title_ascending",
  "furigana",
  "release_date_descending",
  "total_playtime_descending",
];
const SORT_LABELS: Record<GameSort, string> = {
  recently_registered: "games.sort.recentlyRegistered",
  recently_played: "games.sort.recentlyPlayed",
  title_ascending: "games.sort.titleAscending",
  furigana: "games.sort.furigana",
  release_date_descending: "games.sort.releaseDate",
  total_playtime_descending: "games.sort.totalPlaytime",
};
const DEFAULT_SORT: SortPreferences = { sort: "recently_played", reversed: false };

function isGameSort(value: unknown): value is GameSort {
  return typeof value === "string" && (SORTS as readonly string[]).includes(value);
}

function loadSortPreferences(): SortPreferences {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(SORT_STORAGE_KEY) ?? "null");
    if (
      value &&
      typeof value === "object" &&
      "sort" in value &&
      isGameSort(value.sort) &&
      "reversed" in value &&
      typeof value.reversed === "boolean"
    ) {
      return { sort: value.sort, reversed: value.reversed };
    }
  } catch (reason) {
    console.error("Failed to read remote game sort preferences:", reason);
  }
  return DEFAULT_SORT;
}

function saveSortPreferences(preferences: SortPreferences) {
  try {
    localStorage.setItem(SORT_STORAGE_KEY, JSON.stringify(preferences));
  } catch (reason) {
    console.error("Failed to save remote game sort preferences:", reason);
  }
}

function optionalString(value: unknown): value is string | null | undefined {
  return value === undefined || value === null || typeof value === "string";
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function isSearchTerms(value: unknown): value is SearchTerm[] {
  return (
    Array.isArray(value) &&
    value.every(
      (term: unknown) =>
        term &&
        typeof term === "object" &&
        "value" in term &&
        typeof term.value === "string" &&
        "priority" in term &&
        typeof term.priority === "number" &&
        Number.isFinite(term.priority),
    )
  );
}

// Used until the desktop window has generated dictionary-based readings.
function fallbackSearchTerms(game: Game): SearchTerm[] {
  return [
    { value: game.title, priority: 0 },
    { value: game.furigana, priority: 1 },
  ].flatMap(({ value, priority }) => {
    const normalized = value ? normalizeSearchText(value) : "";
    return normalized ? [{ value: normalized, priority }] : [];
  });
}

function isThumbnail(value: unknown): value is Thumbnail {
  if (
    !value ||
    typeof value !== "object" ||
    !("data" in value) ||
    typeof value.data !== "string" ||
    !value.data.startsWith("data:image/jpeg;base64,") ||
    !("wide" in value) ||
    typeof value.wide !== "boolean" ||
    !("source" in value) ||
    ("version" in value && !optionalString(value.version))
  )
    return false;
  return (
    value.source === null ||
    value.source === "fanza" ||
    value.source === "booth" ||
    value.source === "dlsite" ||
    value.source === "steam" ||
    value.source === "vndb" ||
    value.source === "exe"
  );
}

function waitForRetry(delay: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException("Aborted", "AbortError"));
      return;
    }
    const timer = window.setTimeout(() => {
      signal.removeEventListener("abort", abort);
      resolve();
    }, delay);
    function abort() {
      window.clearTimeout(timer);
      reject(new DOMException("Aborted", "AbortError"));
    }
    signal.addEventListener("abort", abort, { once: true });
  });
}

type SandboxieReminder = { open: false } | { open: true; image: string | null; message: string; continuable: boolean };

function sandboxieReminder(value: unknown): SandboxieReminder {
  if (!value || typeof value !== "object" || !("open" in value) || typeof value.open !== "boolean")
    throw new Error("Invalid Sandboxie reminder response");
  if (!value.open) return { open: false };
  if (
    !("image" in value) ||
    (value.image !== null &&
      (typeof value.image !== "string" ||
        !(value.image.startsWith("data:image/png;base64,") || value.image.startsWith("data:image/jpeg;base64,")))) ||
    !("message" in value) ||
    typeof value.message !== "string" ||
    !("continuable" in value) ||
    typeof value.continuable !== "boolean"
  )
    throw new Error("Invalid Sandboxie reminder response");
  return { open: true, image: value.image, message: value.message, continuable: value.continuable };
}

/** The PC a listed game is on, from the hub's answer. */
function gamePc(value: unknown): Game["pc"] {
  if (value === null || value === undefined) return null;
  if (typeof value !== "object" || !("name" in value) || typeof value.name !== "string") {
    throw new Error("Invalid game list response");
  }
  return { name: value.name };
}

/** The name of the other PC that a page reports as not answering. */
function failedPcName(value: unknown): string | null {
  if (value === null || value === undefined) return null;
  if (typeof value !== "object" || !("name" in value) || typeof value.name !== "string") {
    throw new Error("Invalid game list response");
  }
  return value.name;
}

function gamePage(value: unknown): GamePage {
  if (
    !value ||
    typeof value !== "object" ||
    !("games" in value) ||
    !Array.isArray(value.games) ||
    !("more" in value) ||
    typeof value.more !== "boolean" ||
    !("streamGameId" in value) ||
    (value.streamGameId !== null && typeof value.streamGameId !== "string")
  ) {
    throw new Error("Invalid game list response");
  }
  const games = value.games.map((game: unknown): Game => {
    if (
      !game ||
      typeof game !== "object" ||
      !("gameId" in game) ||
      typeof game.gameId !== "string" ||
      !("title" in game) ||
      (typeof game.title !== "string" && game.title !== null) ||
      !("running" in game) ||
      (typeof game.running !== "boolean" && game.running !== null)
    ) {
      throw new Error("Invalid game list response");
    }
    const furigana = "furigana" in game ? game.furigana : null;
    const releaseDate = "releaseDate" in game ? game.releaseDate : null;
    const lastPlayedAt = "lastPlayedAt" in game ? game.lastPlayedAt : null;
    const playtime = "totalPlaytimeSeconds" in game ? game.totalPlaytimeSeconds : 0;
    const searchTerms = "searchTerms" in game ? game.searchTerms : null;
    const pc = "pc" in game ? gamePc(game.pc) : null;
    const screenshotCount = "screenshotCount" in game ? game.screenshotCount : 0;
    if (
      !optionalString(furigana) ||
      !optionalString(releaseDate) ||
      !optionalString(lastPlayedAt) ||
      typeof playtime !== "number" ||
      !Number.isFinite(playtime) ||
      playtime < 0 ||
      typeof screenshotCount !== "number" ||
      !Number.isInteger(screenshotCount) ||
      screenshotCount < 0 ||
      (searchTerms !== null && searchTerms !== undefined && !isSearchTerms(searchTerms))
    ) {
      throw new Error("Invalid game list response");
    }
    return {
      gameId: game.gameId,
      title: remoteTitle({ ...game, title: game.title }),
      running: game.running,
      furigana: furigana ?? null,
      releaseDate: releaseDate ?? null,
      lastPlayedAt: lastPlayedAt ?? null,
      totalPlaytimeSeconds: playtime,
      searchTerms: searchTerms ?? null,
      pc,
      screenshotCount,
    };
  });
  const nextSource = "nextSource" in value ? value.nextSource : null;
  if (!optionalString(nextSource)) throw new Error("Invalid game list response");
  return {
    games,
    more: value.more,
    streamGameId: value.streamGameId,
    nextSource: nextSource ?? null,
    failedPc: "sourceError" in value ? failedPcName(value.sourceError) : null,
  };
}

function gameStatus(value: unknown): GameStatus {
  if (
    !value ||
    typeof value !== "object" ||
    !("runningGameIds" in value) ||
    !isStringArray(value.runningGameIds) ||
    !("uncertainGameIds" in value) ||
    !isStringArray(value.uncertainGameIds) ||
    !("incomplete" in value) ||
    typeof value.incomplete !== "boolean" ||
    !("streamGameId" in value) ||
    (value.streamGameId !== null && typeof value.streamGameId !== "string")
  ) {
    throw new Error("Invalid game status response");
  }
  return {
    runningGameIds: new Set(value.runningGameIds),
    uncertainGameIds: new Set(value.uncertainGameIds),
    incomplete: value.incomplete,
    streamGameId: value.streamGameId,
  };
}

function runningState(game: Game, status: GameStatus | null): boolean | null {
  if (!status) return game.running;
  if (status.runningGameIds.has(game.gameId)) return true;
  return status.incomplete || status.uncertainGameIds.has(game.gameId) ? null : false;
}

type Props = {
  visible: boolean;
  available: boolean;
  onStreamChanged: (available: boolean) => void;
  onStreamReady: () => void;
  onUnauthorized: () => void;
  /** Called when the device must unlock with a passkey first. */
  onLocked: () => void;
  /** The quality of a stream this browser starts. */
  streamQuality: StreamQuality;
  /** Shows only the progress of the game Primula asked for, not the list to choose another from. */
  listHidden?: boolean;
  ref?: Ref<RemoteGamesHandle>;
};

export type RemoteGamesHandle = {
  /** Starts the game's active stream again in the quality, with the progress shown in the list. */
  restartStream: (gameId: string, quality: StreamQuality) => void;
  /** Starts the game's stream as if it were chosen in the list, launching it if it is not running. */
  playGame: (gameId: string) => void;
  /** The listed games that have screenshots, in the list's order. */
  albumGames: () => AlbumGame[];
};

export type AlbumGame = {
  gameId: string;
  title: string | null;
  pcName: string | null;
  count: number;
  /** The game's cover, once the list has loaded it. */
  image: string | null;
};

// The parts of a game that starting its stream needs.
type StreamTarget = Pick<Game, "gameId" | "running">;

export function RemoteGames({
  visible,
  available,
  onStreamChanged,
  onStreamReady,
  onUnauthorized,
  onLocked,
  streamQuality,
  listHidden = false,
  ref,
}: Props) {
  const { t } = useTranslation();
  const [games, setGames] = useState<Game[] | null>(null);
  const [status, setStatus] = useState<GameStatus | null>(null);
  const [streamGameId, setStreamGameId] = useState<string | null>(null);
  const [preferences, setPreferences] = useState(loadSortPreferences);
  const [query, setQuery] = useState("");
  const [selectedPc, setSelectedPc] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [listError, setListError] = useState("");
  // Other PCs that did not answer when the list loaded, so their games are missing.
  const [failedPcs, setFailedPcs] = useState<string[]>([]);
  // The first list is shown as its pages arrive, so that a PC that is slow to answer does not hide
  // the others' games. Later ones replace the list only once they are complete.
  const listComplete = useRef(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [notice, setNotice] = useState("");
  const [progress, setProgress] = useState("");
  const [reminder, setReminder] = useState<{
    image: string | null;
    message: string;
    continuable: boolean;
    continuing: boolean;
  } | null>(null);
  const reminderContinue = useRef<(() => void) | null>(null);
  const [images, setImages] = useState<Record<string, Thumbnail | null>>({});
  const [switchConfirmation, setSwitchConfirmation] = useState<{
    game: StreamTarget;
    confirmation: string;
    restartQuality?: StreamQuality;
  } | null>(null);
  const switchDialog = useRef<HTMLDialogElement>(null);
  const [terminateConfirmation, setTerminateConfirmation] = useState<Game | null>(null);
  const terminateDialog = useRef<HTMLDialogElement>(null);
  const imageCache = useRef<Record<string, Thumbnail | null>>({});
  const imageRequests = useRef(new Set<string>());
  const imageQueue = useRef<{ gameId: string; stored: Thumbnail | null }[]>([]);
  const imageLoading = useRef(false);
  const imageController = useRef(new AbortController());
  const imageObserver = useRef<IntersectionObserver | null>(null);
  const listController = useRef<AbortController | null>(null);
  const active = useRef(true);
  const busyRef = useRef(false);
  const workflow = useRef<AbortController | null>(null);
  const availableRef = useRef(available);
  availableRef.current = available;

  useEffect(() => {
    active.current = true;
    imageController.current = new AbortController();
    const cancel = () => workflow.current?.abort();
    window.addEventListener("pagehide", cancel);
    return () => {
      active.current = false;
      cancel();
      listController.current?.abort();
      imageController.current.abort();
      imageObserver.current?.disconnect();
      imageObserver.current = null;
      imageQueue.current = [];
      // eslint-disable-next-line react-hooks/exhaustive-deps -- not a node; the set is never replaced
      imageRequests.current.clear();
      imageLoading.current = false;
      window.removeEventListener("pagehide", cancel);
    };
  }, []);

  useModalDialog(switchDialog, switchConfirmation !== null);
  useModalDialog(terminateDialog, terminateConfirmation !== null);

  const request = useCallback(
    async (path: string, body: object, signal?: AbortSignal): Promise<unknown> => {
      const response = await post(path, body, signal);
      if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
      // Either way the app leaves for another screen, so callers treat both alike.
      if (response.status === 401 || response.status === 423) {
        if (response.status === 401) onUnauthorized();
        else onLocked();
        throw new Error("unauthorized");
      }
      if (response.status === 504) throw new Error("timeout");
      if (!response.ok) {
        if (response.status === 409) {
          const result: unknown = await response.json();
          if (result && typeof result === "object" && "error" in result && typeof result.error === "string") {
            throw new Error(result.error);
          }
        }
        throw new Error(`HTTP ${response.status}`);
      }
      return response.json();
    },
    [onLocked, onUnauthorized],
  );

  const refresh = useCallback(async () => {
    listController.current?.abort();
    const controller = new AbortController();
    listController.current = controller;
    const signal = controller.signal;
    try {
      const loaded = new Map<string, Game>();
      const failed: string[] = [];
      // This PC's games come first, then each other PC's, which the pages name in turn.
      let source: string | null = null;
      let offset = 0;
      let latestStream: string | null = null;
      for (let page = 0; ; page++) {
        if (page >= MAX_GAME_PAGES) throw new Error("Too many game list pages");
        const result = gamePage(await request("/api/games", source ? { offset, source } : { offset }, signal));
        if (signal.aborted || !active.current) return;
        for (const game of result.games) loaded.set(game.gameId, game);
        if (result.failedPc) failed.push(result.failedPc);
        // The stream this device watches is on one PC, whose pages name it.
        if (result.streamGameId !== null) latestStream = result.streamGameId;
        if (!result.more) break;
        if (!listComplete.current && loaded.size > 0) {
          setGames([...loaded.values()]);
          setLoadingMore(true);
        }
        if (result.nextSource) {
          source = result.nextSource;
          offset = 0;
        } else {
          if (result.games.length === 0) break;
          offset += result.games.length;
        }
      }
      listComplete.current = true;
      setLoadingMore(false);
      setGames([...loaded.values()]);
      setStatus(null);
      setStreamGameId(latestStream);
      setFailedPcs(failed);
      setListError("");
      // The games of a PC that did not answer are missing from the list, not removed.
      if (failed.length === 0) void retainStoredThumbnails(new Set(loaded.keys()));
    } catch (reason) {
      if (signal.aborted || !active.current) return;
      console.error("Failed to load remote games:", reason);
      setLoadingMore(false);
      setListError(t("remote.gamesError"));
    } finally {
      if (listController.current === controller) listController.current = null;
    }
  }, [request, t]);

  const refreshStatus = useCallback(
    async (signal: AbortSignal) => {
      try {
        const result = gameStatus(await request("/api/games/status", {}, signal));
        if (signal.aborted || !active.current) return;
        setStatus(result);
        setStreamGameId(result.streamGameId);
      } catch (reason) {
        if (signal.aborted || !active.current) return;
        console.error("Failed to load remote game status:", reason);
      }
    },
    [request],
  );

  async function workflowRequest(path: string, body: object, signal: AbortSignal) {
    if (signal.aborted) throw new DOMException("Aborted", "AbortError");
    const requestController = new AbortController();
    const abort = () => requestController.abort();
    let timedOut = false;
    signal.addEventListener("abort", abort, { once: true });
    const timer = window.setTimeout(() => {
      timedOut = true;
      requestController.abort();
    }, REQUEST_TIMEOUT_MS);
    try {
      return await request(path, body, requestController.signal);
    } catch (reason) {
      if (timedOut && !signal.aborted) throw new Error("timeout");
      throw reason;
    } finally {
      window.clearTimeout(timer);
      signal.removeEventListener("abort", abort);
    }
  }

  useEffect(() => {
    if (busy || !visible) return;
    void refresh();
    const reload = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    document.addEventListener("visibilitychange", reload);
    return () => {
      document.removeEventListener("visibilitychange", reload);
      listController.current?.abort();
    };
  }, [available, busy, visible, refresh]);

  // A PC that did not answer may still be starting, so its games are asked for until it does.
  const pcsFailed = failedPcs.length > 0;
  useEffect(() => {
    if (!pcsFailed || busy || !visible) return;
    let stopped = false;
    let timer: number | undefined;
    const schedule = () => {
      timer = window.setTimeout(async () => {
        if (document.visibilityState === "visible" && !listController.current) await refresh();
        if (!stopped) schedule();
      }, FAILED_PCS_RETRY_MS);
    };
    schedule();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [pcsFailed, busy, visible, refresh]);

  useEffect(() => {
    if (busy || !visible) return;
    const controller = new AbortController();
    let timer: number | undefined;
    const poll = async () => {
      if (document.visibilityState === "visible") await refreshStatus(controller.signal);
      if (!controller.signal.aborted) timer = window.setTimeout(() => void poll(), STATUS_INTERVAL_MS);
    };
    // Checked at once, since the list shown until it reloads is from before the last game started.
    void poll();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [busy, visible, refreshStatus]);

  const requestRef = useRef(request);
  requestRef.current = request;

  const loadQueuedImages = useCallback(async () => {
    if (imageLoading.current) return;
    imageLoading.current = true;
    const signal = imageController.current.signal;
    try {
      for (let next = imageQueue.current.shift(); next !== undefined; next = imageQueue.current.shift()) {
        if (signal.aborted) return;
        const { gameId, stored } = next;
        try {
          const value = await requestRef.current(
            "/api/games/thumbnail",
            stored?.version ? { gameId, version: stored.version } : { gameId },
            signal,
          );
          if (signal.aborted) return;
          if (stored && value && typeof value === "object" && "unchanged" in value && value.unchanged === true) {
            imageCache.current[gameId] = stored;
            continue;
          }
          if (
            !value ||
            typeof value !== "object" ||
            !("image" in value) ||
            (value.image !== null && !isThumbnail(value.image))
          ) {
            throw new Error("Invalid thumbnail response");
          }
          const image = value.image;
          imageCache.current[gameId] = image;
          setImages((current) => ({ ...current, [gameId]: image }));
          if (image?.version) void storeThumbnail(gameId, image);
          else if (stored) void removeStoredThumbnail(gameId);
        } catch (reason) {
          if (signal.aborted) return;
          imageRequests.current.delete(gameId);
          console.error("Failed to load remote thumbnail:", reason);
        }
      }
    } finally {
      if (!signal.aborted) imageLoading.current = false;
    }
  }, []);

  const requestImage = useCallback(
    async (gameId: string) => {
      if (gameId in imageCache.current || imageRequests.current.has(gameId)) return;
      imageRequests.current.add(gameId);
      const signal = imageController.current.signal;
      const value = await readStoredThumbnail(gameId);
      if (signal.aborted) return;
      const stored = isThumbnail(value) ? value : null;
      if (stored) setImages((current) => ({ ...current, [gameId]: stored }));
      imageQueue.current.push({ gameId, stored });
      void loadQueuedImages();
    },
    [loadQueuedImages],
  );

  const observeCard = useCallback(
    (node: HTMLLIElement | null) => {
      const gameId = node?.dataset.gameId;
      if (!node || !gameId) return;
      if (typeof IntersectionObserver === "undefined") {
        void requestImage(gameId);
        return;
      }
      imageObserver.current ??= new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            const id = entry.target instanceof HTMLElement ? entry.target.dataset.gameId : undefined;
            if (entry.isIntersecting && id) void requestImage(id);
          }
        },
        { rootMargin: "50% 0px" },
      );
      const observer = imageObserver.current;
      observer.observe(node);
      return () => observer.unobserve(node);
    },
    [requestImage],
  );

  const retainedRunning = useRef<ReadonlySet<string>>(new Set());
  const locale = document.documentElement.lang || navigator.language;
  const displayedGames = useMemo(() => {
    if (!games) return null;
    const sorted = sortGames(
      games,
      sortForLanguage(preferences.sort, locale),
      locale,
      preferences.reversed,
      t("games.unknownTitle"),
    );
    // Like the desktop list, keep a previously running game prioritized while its state is uncertain.
    const previous = retainedRunning.current;
    const running = new Set(
      games
        .filter((game) => {
          const state = runningState(game, status);
          return state === true || (state === null && previous.has(game.gameId));
        })
        .map((game) => game.gameId),
    );
    retainedRunning.current = running;
    return prioritizeRunningGames(sorted, running);
  }, [games, locale, preferences, status, t]);

  const searchCandidates = useMemo(
    () =>
      (games ?? []).map((game) => ({
        id: game.gameId,
        title: game.title,
        terms: game.searchTerms ?? fallbackSearchTerms(game),
        game,
      })),
    [games],
  );
  const searching = normalizeSearchText(query).length > 0;
  // A PC that does not answer stays a choice, so that choosing it is not undone while it is away.
  const pcs = useMemo(
    () => [...new Set([...(games ?? []).flatMap((game) => game.pc?.name ?? []), ...failedPcs])],
    [games, failedPcs],
  );
  // A hub names the PC of every game, its own included, only when it lists other PCs, so the first page already tells
  // that the choice of PC belongs here, before the other PCs' games arrive.
  const multiplePcs = pcs.length > 0;
  const pcFilter = multiplePcs && selectedPc !== null && pcs.includes(selectedPc) ? selectedPc : null;
  const visibleGames = useMemo(() => {
    const found =
      displayedGames && searching
        ? searchIndex(searchCandidates, query, locale, Number.POSITIVE_INFINITY).map((candidate) => candidate.game)
        : displayedGames;
    return pcFilter === null ? found : (found?.filter((game) => game.pc?.name === pcFilter) ?? null);
  }, [displayedGames, locale, pcFilter, query, searchCandidates, searching]);
  // The search and the sort sit beside the refresh button only while there is a list to narrow down.
  const listShown = !!displayedGames && !!visibleGames && displayedGames.length > 0;

  function updatePreferences(next: SortPreferences) {
    setPreferences(next);
    saveSortPreferences(next);
  }

  const ascending =
    (preferences.sort === "title_ascending" || preferences.sort === "furigana") !== preferences.reversed;

  function reportActionError(reason: unknown) {
    console.error("Remote game action failed:", reason);
    const code = reason instanceof TypeError ? "unknown_outcome" : reason instanceof Error ? reason.message : "";
    const known = [
      "not_found",
      "launch_in_progress",
      "running_check_error",
      "focus_error",
      "window_not_found",
      "stream_start_failed",
      "sandboxie_disabled",
      "sandboxie_launch_error",
      "sandboxie_reminder",
      "box_snapshot_busy",
      "game_archived",
      "stream_already_active",
      "timeout",
      "unknown_outcome",
      "game_terminate_timeout",
      "game_terminate_denied",
      "peer_unreachable",
      "peer_rejected",
      "peer_protocol_mismatch",
      "peer_unavailable",
      "peer_not_found",
      "stream_unavailable",
    ];
    setError(t(known.includes(code) ? `remote.gameErrors.${code}` : "remote.gameActionError"));
  }

  /** Resolves true when Continue is pressed for the reminder, or false after the delay. */
  function waitForReminderAction(delay: number, signal: AbortSignal): Promise<boolean> {
    return new Promise((resolve, reject) => {
      if (signal.aborted) {
        reject(new DOMException("Aborted", "AbortError"));
        return;
      }
      const finish = (pressed: boolean) => {
        window.clearTimeout(timer);
        signal.removeEventListener("abort", abort);
        reminderContinue.current = null;
        resolve(pressed);
      };
      const timer = window.setTimeout(() => finish(false), delay);
      function abort() {
        window.clearTimeout(timer);
        reminderContinue.current = null;
        reject(new DOMException("Aborted", "AbortError"));
      }
      signal.addEventListener("abort", abort, { once: true });
      reminderContinue.current = () => finish(true);
    });
  }

  /**
   * Waits until the Sandboxie support reminder on the PC has closed, either because Continue was
   * pressed here or because it was closed on the PC. A sandboxed game does not start while it is open.
   */
  async function resolveSandboxieReminder(signal: AbortSignal) {
    let unavailable = false;
    try {
      for (;;) {
        const state = sandboxieReminder(await workflowRequest("/api/sandboxie/reminder", {}, signal));
        if (!state.open) return;
        if (!active.current) throw new DOMException("Aborted", "AbortError");
        setProgress(t("remote.sandboxieReminder"));
        setReminder({
          image: state.image,
          message: state.message,
          continuable: state.continuable && !unavailable,
          continuing: false,
        });
        if (!(await waitForReminderAction(REMINDER_POLL_MS, signal))) continue;
        setReminder((current) => current && { ...current, continuing: true });
        try {
          await workflowRequest("/api/sandboxie/reminder/continue", {}, signal);
          return;
        } catch (reason) {
          if (!(reason instanceof Error) || reason.message !== "sandboxie_reminder_continue_unavailable") throw reason;
          unavailable = true;
        }
      }
    } finally {
      reminderContinue.current = null;
      if (active.current) setReminder(null);
    }
  }

  async function terminateGame(game: Game) {
    if (busyRef.current) return;
    busyRef.current = true;
    const controller = new AbortController();
    workflow.current = controller;
    setBusy(true);
    setError("");
    setNotice(t("remote.terminatingGame"));
    try {
      await workflowRequest("/api/games/terminate", { gameId: game.gameId }, controller.signal);
      if (active.current) setNotice(t("remote.gameTerminated"));
    } catch (reason) {
      if (!active.current) return;
      if (reason instanceof Error && reason.message === "game_not_running") {
        setNotice(t("remote.gameAlreadyExited"));
        return;
      }
      setNotice("");
      reportActionError(reason);
    } finally {
      if (workflow.current === controller) workflow.current = null;
      busyRef.current = false;
      if (active.current) setBusy(false);
    }
  }

  // The game is being streamed, so it is running.
  useImperativeHandle(ref, () => ({
    restartStream: (gameId, quality) => void startGame({ gameId, running: true }, undefined, quality),
    playGame: (gameId) => void playGame(gameId),
    albumGames: () =>
      (displayedGames ?? [])
        .filter((game) => game.screenshotCount > 0)
        .map((game) => ({
          gameId: game.gameId,
          title: game.title,
          pcName: game.pc?.name ?? null,
          count: game.screenshotCount,
          image: images[game.gameId]?.data ?? null,
        })),
  }));

  // A game whose state is unknown is streamed if it has a window, and launched only if it has none.
  async function playGame(gameId: string) {
    try {
      const result = gameStatus(await workflowRequest("/api/games/status", {}, new AbortController().signal));
      if (!active.current) return;
      setStatus(result);
      setStreamGameId(result.streamGameId);
      const running = result.incomplete || result.runningGameIds.has(gameId) || result.uncertainGameIds.has(gameId);
      await startGame({ gameId, running });
    } catch (reason) {
      if (active.current) reportActionError(reason);
    }
  }

  // A restart quality restarts the game's active stream in it when the quality differs; otherwise an active stream
  // of the game is reopened as it is, and a new one uses this browser's setting.
  async function startGame(game: StreamTarget, confirmation?: string, restartQuality?: StreamQuality) {
    if (busyRef.current || (game.running === null && (!availableRef.current || streamGameId !== game.gameId))) return;
    busyRef.current = true;
    const controller = new AbortController();
    workflow.current = controller;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      setProgress(t("remote.preparingStream"));
      const prepared = await workflowRequest(
        "/api/stream/prepare",
        { gameId: game.gameId, confirmation: confirmation ?? null, quality: restartQuality ?? null },
        controller.signal,
      );
      if (
        !prepared ||
        typeof prepared !== "object" ||
        !("status" in prepared) ||
        (prepared.status !== "active" &&
          prepared.status !== "stopped" &&
          prepared.status !== "inactive" &&
          (prepared.status !== "confirmation_required" ||
            !("confirmation" in prepared) ||
            typeof prepared.confirmation !== "string"))
      ) {
        throw new Error("Invalid stream preparation response");
      }
      if (!active.current || controller.signal.aborted) return;
      if (
        prepared.status === "confirmation_required" &&
        "confirmation" in prepared &&
        typeof prepared.confirmation === "string"
      ) {
        setSwitchConfirmation({ game, confirmation: prepared.confirmation, restartQuality });
        return;
      }
      if (prepared.status === "active") {
        onStreamReady();
        return;
      }
      if (prepared.status === "stopped" || availableRef.current) onStreamChanged(false);
      let deadline = Date.now() + WINDOW_WAIT_MS;
      let needsLaunch = !game.running;
      let launchCompleted = false;
      let streamStartRetries = 0;
      for (;;) {
        if (controller.signal.aborted) throw new DOMException("Aborted", "AbortError");
        try {
          if (needsLaunch) {
            setProgress(t("remote.startingGame"));
            await workflowRequest("/api/games/launch", { gameId: game.gameId }, controller.signal);
            needsLaunch = false;
            launchCompleted = true;
          }
          setProgress(t("remote.startingStream"));
          await workflowRequest(
            "/api/stream/start",
            { gameId: game.gameId, quality: restartQuality ?? streamQuality },
            controller.signal,
          );
          break;
        } catch (reason) {
          if (!controller.signal.aborted && reason instanceof Error && reason.message === "sandboxie_reminder") {
            // The game did not start, so it is launched again once the reminder has closed.
            await resolveSandboxieReminder(controller.signal);
            needsLaunch = true;
            launchCompleted = false;
            streamStartRetries = 0;
            deadline = Date.now() + WINDOW_WAIT_MS;
            continue;
          }
          if (
            !controller.signal.aborted &&
            reason instanceof Error &&
            reason.message === "stream_start_failed" &&
            launchCompleted &&
            streamStartRetries < STREAM_START_RETRIES &&
            Date.now() < deadline
          ) {
            streamStartRetries++;
            setProgress(t("remote.waitingForWindow"));
            await waitForRetry(Math.min(WINDOW_RETRY_MS, deadline - Date.now()), controller.signal);
            if (Date.now() >= deadline) throw reason;
            continue;
          }
          if (
            controller.signal.aborted ||
            !(reason instanceof Error) ||
            reason.message !== "window_not_found" ||
            Date.now() >= deadline
          )
            throw reason;
          if (!launchCompleted) needsLaunch = true;
          setProgress(t("remote.waitingForWindow"));
          await waitForRetry(Math.min(WINDOW_RETRY_MS, deadline - Date.now()), controller.signal);
          if (Date.now() >= deadline) throw reason;
        }
      }
      if (!active.current || controller.signal.aborted) return;
      onStreamReady();
    } catch (reason) {
      if (!active.current) return;
      if (controller.signal.aborted) setNotice(t("remote.launchCancelled"));
      else reportActionError(reason);
    } finally {
      if (workflow.current === controller) workflow.current = null;
      busyRef.current = false;
      if (active.current) {
        setBusy(false);
        setProgress("");
      }
    }
  }

  return (
    <section className="remote-games">
      {!listHidden && (
        <div className="remote-games-header">
          <h2 className="remote-games-heading">{t("remote.games")}</h2>
          {listShown && (
            <div className="remote-search">
              <Search aria-hidden="true" className="remote-search-icon" />
              <input
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                aria-label={t("remote.searchGames")}
                placeholder={t("remote.searchGames")}
                autoComplete="off"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                enterKeyHint="search"
              />
              {query && (
                <button
                  type="button"
                  className="remote-search-clear"
                  onClick={() => setQuery("")}
                  aria-label={t("search.clear")}
                  title={t("search.clear")}
                >
                  <X aria-hidden="true" />
                </button>
              )}
            </div>
          )}
          {listShown && (multiplePcs || !searching) && (
            <div className="remote-games-toolbar">
              {multiplePcs && (
                <label className="remote-sort remote-pc-filter">
                  <span>{t("remote.pcFilter")}</span>
                  <select value={pcFilter ?? ""} onChange={(event) => setSelectedPc(event.target.value || null)}>
                    <option value="">{t("remote.allPcs")}</option>
                    {pcs.map((name) => (
                      <option key={name} value={name}>
                        {name}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {!searching && (
                <>
                  <label className="remote-sort">
                    <span>{t("games.sortBy")}</span>
                    <select
                      value={sortForLanguage(preferences.sort, locale)}
                      onChange={(event) => {
                        if (isGameSort(event.target.value))
                          updatePreferences({ ...preferences, sort: event.target.value, reversed: false });
                      }}
                    >
                      {SORTS.filter((sort) => sort !== "furigana" || !showsRomanized(locale)).map((sort) => (
                        <option key={sort} value={sort}>
                          {t(SORT_LABELS[sort])}
                        </option>
                      ))}
                    </select>
                  </label>
                  <button
                    type="button"
                    onClick={() => updatePreferences({ ...preferences, reversed: !preferences.reversed })}
                    aria-label={t(ascending ? "games.sort.switchToDescending" : "games.sort.switchToAscending")}
                  >
                    {ascending ? <ArrowUp aria-hidden="true" /> : <ArrowDown aria-hidden="true" />}
                    <span className="remote-sort-direction-label">
                      {t(ascending ? "games.sort.ascending" : "games.sort.descending")}
                    </span>
                  </button>
                </>
              )}
            </div>
          )}
          <button
            type="button"
            className="remote-icon-button remote-games-refresh"
            disabled={busy}
            onClick={() => void refresh()}
            aria-label={t("remote.refreshGames")}
            title={t("remote.refreshGames")}
          >
            <RefreshCw aria-hidden="true" />
          </button>
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      {listError && <p role="alert">{listError}</p>}
      {failedPcs.length > 0 && (
        <p role="status" className="remote-games-note">
          {t("remote.pcsUnavailable", { names: failedPcs.join(t("remote.pcNameSeparator")) })}
        </p>
      )}
      {loadingMore && <p role="status">{t("remote.gamesLoading")}</p>}
      {notice && <p role="status">{notice}</p>}
      {progress && (
        <div className="remote-games-progress">
          <p role="status">{progress}</p>
          {reminder && (
            <div className="remote-sandboxie-reminder">
              {reminder.image ? (
                <img className="remote-sandboxie-reminder-image" src={reminder.image} alt={reminder.message} />
              ) : (
                <p className="remote-sandboxie-reminder-message">{reminder.message}</p>
              )}
              {reminder.continuable ? (
                <button type="button" disabled={reminder.continuing} onClick={() => reminderContinue.current?.()}>
                  {t("remote.sandboxieReminderContinue")}
                </button>
              ) : (
                <p>{t("remote.sandboxieReminderClosePc")}</p>
              )}
            </div>
          )}
          <button type="button" onClick={() => workflow.current?.abort()}>
            {t("remote.cancelLaunch")}
          </button>
        </div>
      )}
      {listHidden ? (
        !progress && <p>{t("remote.openFromPrimula")}</p>
      ) : !displayedGames || !visibleGames ? (
        !listError && <p>{t("remote.gamesLoading")}</p>
      ) : displayedGames.length === 0 ? (
        <p>{t("remote.gamesEmpty")}</p>
      ) : (
        <>
          {visibleGames.length === 0 && <p role="status">{t("remote.searchNoResults")}</p>}
          <ul className="remote-game-grid">
            {visibleGames.map((game) => {
              const item = { ...game, running: runningState(game, status) };
              const image = images[item.gameId];
              const display = image && thumbnailDisplay(image.source, image.wide);
              const streaming = available && streamGameId === item.gameId;
              const title = item.title || t("remote.untitledGame");
              return (
                <li key={item.gameId} ref={observeCard} data-game-id={item.gameId} className="remote-game-card">
                  <button
                    className="remote-game-cover"
                    onClick={() => void startGame(item)}
                    disabled={busy || (item.running === null && !streaming)}
                    aria-label={t("remote.launchGameNamed", { title })}
                  >
                    {image ? (
                      <img src={image.data} alt="" loading="lazy" className={`remote-thumbnail-${display}`} />
                    ) : (
                      <span className="remote-game-placeholder" aria-hidden="true">
                        {Array.from(title)[0]}
                      </span>
                    )}
                    <span className="remote-game-badges">
                      {item.running && (
                        <span className="remote-game-badge">
                          <span className="remote-running-dot" aria-hidden="true">
                            ●
                          </span>
                          {t("remote.gameRunning")}
                        </span>
                      )}
                      {streaming && (
                        <span className="remote-game-badge">
                          <span className="remote-streaming-dot" aria-hidden="true">
                            ●
                          </span>
                          {t("remote.gameStreaming")}
                        </span>
                      )}
                    </span>
                    {item.pc && (
                      <span className="remote-game-badge remote-game-pc">
                        <Monitor aria-hidden="true" />
                        <span>{item.pc.name}</span>
                      </span>
                    )}
                  </button>
                  <div className="remote-game-title">{title}</div>
                  {item.running === null && !streaming && (
                    <div role="status" className="remote-game-unknown">
                      {t("remote.gameUnknown")}
                    </div>
                  )}
                  {item.running === true && (
                    <button
                      type="button"
                      className="remote-game-terminate"
                      disabled={busy}
                      onClick={() => setTerminateConfirmation(item)}
                      aria-label={t("remote.terminateGameNamed", { title })}
                    >
                      <Power aria-hidden="true" />
                      {t("remote.forceExitGame")}
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        </>
      )}
      {switchConfirmation && (
        <dialog
          ref={switchDialog}
          aria-labelledby="remote-switch-confirmation"
          onCancel={(event) => {
            event.preventDefault();
            setSwitchConfirmation(null);
          }}
        >
          <p id="remote-switch-confirmation">
            {t(switchConfirmation.restartQuality ? "remote.switchQualityConfirmation" : "remote.switchConfirmation")}
          </p>
          <div className="controls">
            <button data-autofocus onClick={() => setSwitchConfirmation(null)}>
              {t("remote.cancelSwitch")}
            </button>
            <button
              onClick={() => {
                const { game, confirmation, restartQuality } = switchConfirmation;
                setSwitchConfirmation(null);
                void startGame(game, confirmation, restartQuality);
              }}
            >
              {t("remote.confirmSwitch")}
            </button>
          </div>
        </dialog>
      )}
      {terminateConfirmation && (
        <dialog
          ref={terminateDialog}
          aria-labelledby="remote-terminate-confirmation"
          aria-describedby="remote-terminate-hint"
          onCancel={(event) => {
            event.preventDefault();
            setTerminateConfirmation(null);
          }}
        >
          <p id="remote-terminate-confirmation">
            {t("remote.terminateConfirmation", {
              title: terminateConfirmation.title || t("remote.untitledGame"),
            })}
          </p>
          <div id="remote-terminate-hint">
            <p>{t("remote.forceExitGameHint")}</p>
            <p>{t("remote.listTerminateHint")}</p>
          </div>
          <div className="controls">
            <button data-autofocus onClick={() => setTerminateConfirmation(null)}>
              {t("remote.cancelExitGame")}
            </button>
            <button
              className="remote-confirm-danger"
              onClick={() => {
                const game = terminateConfirmation;
                setTerminateConfirmation(null);
                void terminateGame(game);
              }}
            >
              {t("remote.forceExitGame")}
            </button>
          </div>
        </dialog>
      )}
    </section>
  );
}
