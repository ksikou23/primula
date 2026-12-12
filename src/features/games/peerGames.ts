import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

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
};

type PeerGames = { games: PeerGame[]; failedPcs: string[] };

const REFRESH_MS = 60_000;
const EMPTY: PeerGames = { games: [], failedPcs: [] };

let state: PeerGames = EMPTY;
let loadedJson = JSON.stringify(EMPTY);
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | undefined;
let loading = false;

async function load() {
  loading = true;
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
    if (listeners.size > 0) timer = setTimeout(() => void load(), REFRESH_MS);
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1 && !loading) void load();
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
  };
}

/** The other PCs' games, read again every minute while a screen shows them. */
export function usePeerGames(): PeerGames {
  return useSyncExternalStore(subscribe, () => state);
}
