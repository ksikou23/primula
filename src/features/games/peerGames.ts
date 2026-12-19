import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import type { SearchTerm } from "../search/searchIndex";

/** A game on another PC that this PC shows among its own as the PC's hub. */
export type PeerGame = {
  /** The ID that the remote of this PC gives the game. */
  gameId: string;
  pcId: string;
  pcName: string;
  /** The game's ID on its PC. */
  peerGameId: string;
  title: string | null;
  romanizedTitle: string | null;
  furigana: string | null;
  releaseDate: string | null;
  lastPlayedAt: string | null;
  totalPlaytimeSeconds: number;
  running: boolean | null;
  /** Whether its PC streams it. */
  streaming: boolean;
  /** What its PC finds it by, or null until Primula there has prepared it. */
  searchTerms: SearchTerm[] | null;
};

type PeerGames = { games: PeerGame[]; failedPcs: string[] };

const REFRESH_MS = 60_000;
/** Coming back to Primula reads the games again, unless they were read this recently. */
const FOCUS_REFRESH_MS = 15_000;
const EMPTY: PeerGames = { games: [], failedPcs: [] };

let state: PeerGames = EMPTY;
let loadedJson = JSON.stringify(EMPTY);
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | undefined;
let loading = false;
// A change reported while the games are being read, which they may be read from before it.
let changedWhileLoading = false;
let loadedAt = 0;
let unlisten: Promise<UnlistenFn> | undefined;

async function load() {
  loading = true;
  loadedAt = Date.now();
  try {
    const result = await invoke<PeerGames>("get_peer_games");
    const json = JSON.stringify(result);
    if (json !== loadedJson) {
      loadedJson = json;
      state = result;
      for (const listener of listeners) listener();
    }
  } catch (reason) {
    // A PC whose remote is off is not a hub for now, so it has no other PCs' games to show.
    console.debug("Other PCs' games are unavailable:", reason);
  } finally {
    loading = false;
    if (listeners.size > 0) {
      const again = changedWhileLoading;
      changedWhileLoading = false;
      if (again) void load();
      else timer = setTimeout(() => void load(), REFRESH_MS);
    }
  }
}

// Reported by the hub when a game of another PC started, exited or began streaming through it, such as one opened
// from the list: shown at once rather than at the next reading.
function changed() {
  if (loading) {
    changedWhileLoading = true;
    return;
  }
  clearTimeout(timer);
  void load();
}

// A game opened from the list is played in another window, so its state has likely changed when Primula is back.
function focused() {
  if (loading || Date.now() - loadedAt < FOCUS_REFRESH_MS) return;
  clearTimeout(timer);
  void load();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1) {
    window.addEventListener("focus", focused);
    unlisten = listen("peer-games-changed", changed).catch((reason: unknown) => {
      console.error("Failed to subscribe to changes of other PCs' games:", reason);
      return () => {};
    });
    if (!loading) void load();
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    window.removeEventListener("focus", focused);
    void unlisten?.then((stop) => stop());
    unlisten = undefined;
    clearTimeout(timer);
    timer = undefined;
  };
}

function subscribeToNothing() {
  return () => {};
}

/**
 * The other PCs' games, read again every minute, when Primula is back in front and when the hub reports a change,
 * while a screen shows them. While not `active`, those read last are kept as they are.
 */
export function usePeerGames(active = true): PeerGames {
  return useSyncExternalStore(active ? subscribe : subscribeToNothing, () => state);
}
