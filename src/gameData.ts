import i18n from "i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import type { BrandSnapshot } from "./features/brands/brands";
import { localizeGameData } from "./features/games/gameLanguage";
import type { DailyActivity, History } from "./features/playtime/PlaytimeHistory";
import { localToday } from "./features/playtime/activity";
import {
  getPlaytimeSaved,
  notifyPlaytimeSaved,
  resetPlaytimeSaved,
  setPlaytimeSavedConnection,
} from "./features/playtime/usePlaytimeSaved";

export type Game = {
  gameId: string;
  title: string | null;
  executablePath: string;
  linkedId: number | null;
  /** The game on VNDB: the one linked, or the one its ErogameScape game names. */
  vndbId?: string | null;
  /** The title for people who may not read Japanese, when it differs from the title. */
  romanizedTitle?: string | null;
  furigana: string | null;
  vndbAliases: string[];
  releaseDate: string | null;
  lastPlayedAt: string | null;
  /** When the game was registered, in the same UTC format as `lastPlayedAt`. */
  registeredAt?: string;
  totalPlaytimeSeconds: number;
  /** How long the game usually takes, from ErogameScape or VNDB. */
  typicalPlaytimeMinutes?: number | null;
  /** Whether the game's Sandboxie box has been moved to the archive. */
  archived?: boolean;
};
export type LatestHistoryRecord = {
  date: string;
  playtimeSeconds: number;
  activityMinutes: number[];
};
export type GameData = {
  games: Game[];
  brands: BrandSnapshot;
  latestHistory: { gameId: string; record: LatestHistoryRecord | null }[];
};
export type GameDataSnapshot = GameData & {
  gamesById: ReadonlyMap<string, Game>;
  historyById: ReadonlyMap<string, LatestHistoryRecord | null>;
  // Save notifications already included in this database snapshot.
  playtimeRevision: number;
};
type State = {
  data: GameDataSnapshot | null;
  error: unknown;
  notificationError: boolean;
  revision: number;
};

let state: State = { data: null, error: null, notificationError: false, revision: 0 };
const listeners = new Set<() => void>();
let dispose: (() => void) | undefined;
let request: Promise<void> | undefined;
let changeVersion = 0;
let session = 0;
// The last snapshot as received, so an unchanged reload does not make every screen that shows the games render again.
let loadedJson: string | undefined;
// The last snapshot before its titles were chosen for the language.
let loadedData: GameData | undefined;

function notify() {
  for (const listener of listeners) listener();
}

export function getGameDataState(): State {
  return state;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useGameData(): State {
  return useSyncExternalStore(subscribe, getGameDataState);
}

/** Keeps the previous object of each unchanged game, so only the screens' parts showing a changed game render again. */
function keepUnchangedGames(games: Game[], previous: ReadonlyMap<string, Game> | undefined): Game[] {
  if (!previous) return games;
  return games.map((game) => {
    const kept = previous.get(game.gameId);
    return kept && JSON.stringify(kept) === JSON.stringify(game) ? kept : game;
  });
}

/** Shows the received data in the current language. */
function localizedSnapshot(received: GameData): GameDataSnapshot {
  const data = localizeGameData(received, i18n.resolvedLanguage ?? i18n.language ?? "ja");
  const games = keepUnchangedGames(data.games, state.data?.gamesById);
  return {
    ...data,
    games,
    gamesById: new Map(games.map((game) => [game.gameId, game])),
    historyById: new Map(data.latestHistory.map((item) => [item.gameId, item.record])),
    playtimeRevision: getPlaytimeSaved().revision,
  };
}

function onLanguageChanged() {
  if (!loadedData || !state.data) return;
  const { playtimeRevision } = state.data;
  state = {
    ...state,
    revision: state.revision + 1,
    data: { ...localizedSnapshot(loadedData), playtimeRevision },
  };
  notify();
}

export function refreshGameData(): Promise<void> {
  changeVersion++;
  if (request) return request;
  const currentSession = session;
  request = (async () => {
    for (;;) {
      const version = changeVersion;
      try {
        const data = await invoke<GameData>("get_game_data_snapshot");
        if (currentSession !== session) return;
        if (version !== changeVersion) continue;
        const json = JSON.stringify(data);
        if (json === loadedJson && state.data && state.error === null) return;
        loadedJson = json;
        loadedData = data;
        state = {
          ...state,
          error: null,
          revision: state.revision + 1,
          data: localizedSnapshot(data),
        };
        notify();
        return;
      } catch (error) {
        if (currentSession !== session) return;
        console.error("Failed to load shared game data:", error);
        if (version !== changeVersion) continue;
        state = { ...state, error };
        notify();
        throw error;
      }
    }
  })().finally(() => {
    if (currentSession === session) request = undefined;
  });
  return request;
}

export function disposeGameData() {
  session++;
  dispose?.();
  dispose = undefined;
  request = undefined;
  loadedJson = undefined;
  loadedData = undefined;
  resetPlaytimeSaved();
}

export async function reloadGameData(): Promise<boolean> {
  try {
    await refreshGameData();
    return true;
  } catch {
    return false;
  }
}

export async function initializeGameData() {
  disposeGameData();
  state = { data: null, error: null, notificationError: false, revision: 0 };
  const currentSession = session;
  const stops: UnlistenFn[] = [];
  const retries = new Set<ReturnType<typeof setTimeout>>();
  const connected = new Set<string>();
  const failed = new Set<string>();
  const events = ["game-data-changed", "game-titles-changed", "playtime-saved"];
  let ready = false;
  function reload() {
    if (currentSession !== session) return;
    void reloadGameData();
  }
  async function connect(event: string) {
    try {
      const stop = await listen<string[]>(event, ({ payload }) => {
        if (currentSession !== session) return;
        if (event === "playtime-saved") notifyPlaytimeSaved(payload);
        if (ready) reload();
        else changeVersion++;
      });
      if (currentSession !== session) {
        await stop();
        return;
      }
      stops.push(stop);
      connected.add(event);
      if (event === "playtime-saved") setPlaytimeSavedConnection(true, failed.has(event));
      failed.delete(event);
      state = { ...state, notificationError: connected.size !== events.length };
      notify();
      if (ready) reload();
    } catch (error) {
      if (currentSession !== session) return;
      console.error("Failed to subscribe to shared game data:", error);
      failed.add(event);
      if (event === "playtime-saved") setPlaytimeSavedConnection(false);
      state = { ...state, notificationError: true };
      notify();
      const retry = setTimeout(() => {
        retries.delete(retry);
        void connect(event);
      }, 1000);
      retries.add(retry);
    }
  }
  function onVisible() {
    if (document.visibilityState === "visible") reload();
  }
  const timer = window.setInterval(reload, 60_000);
  window.addEventListener("focus", onVisible);
  i18n.on("languageChanged", onLanguageChanged);
  document.addEventListener("visibilitychange", onVisible);
  dispose = () => {
    window.clearInterval(timer);
    i18n.off("languageChanged", onLanguageChanged);
    window.removeEventListener("focus", onVisible);
    document.removeEventListener("visibilitychange", onVisible);
    for (const retry of retries) clearTimeout(retry);
    for (const stop of stops) {
      void Promise.resolve()
        .then(stop)
        .catch((error: unknown) => {
          console.error("Failed to unsubscribe from shared game data:", error);
        });
    }
  };
  await Promise.all(events.map(connect));
  if (currentSession !== session) return;
  ready = true;
  await refreshGameData();
}

export function initialPlaytimeHistory(data: GameDataSnapshot, gameId?: string, today = localToday()): History {
  let date = today;
  const activities: DailyActivity[] = [];
  if (gameId !== undefined) {
    const game = data.gamesById.get(gameId);
    if (!game) throw new Error("Game not found in shared data");
    if (!data.historyById.has(gameId)) throw new Error("Latest game history not loaded");
    const record = data.historyById.get(gameId);
    if (record) {
      date = record.date;
      activities.push({
        gameId,
        title: game.title,
        playtimeSeconds: record.playtimeSeconds,
        activityMinutes: record.activityMinutes,
      });
    }
  } else {
    const records = data.latestHistory.filter((item) => item.record !== null);
    if (records.length > 0) {
      date = records.reduce(
        (latest, item) => (item.record && item.record.date > latest ? item.record.date : latest),
        "",
      );
      for (const item of records) {
        const game = data.gamesById.get(item.gameId);
        if (!game) throw new Error("History game not found in shared data");
        if (item.record?.date === date)
          activities.push({
            gameId: item.gameId,
            title: game.title,
            playtimeSeconds: item.record.playtimeSeconds,
            activityMinutes: item.record.activityMinutes,
          });
      }
      activities.sort(
        (a, b) =>
          b.playtimeSeconds - a.playtimeSeconds ||
          ((a.title ?? "") < (b.title ?? "") ? -1 : (a.title ?? "") > (b.title ?? "") ? 1 : 0) ||
          (a.gameId < b.gameId ? -1 : a.gameId > b.gameId ? 1 : 0),
      );
    }
  }
  return { date, activities };
}
