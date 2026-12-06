import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { watchBackendChanges } from "@/lib/backendChanges";

export type RunningGame = {
  gameId: string;
  title: string | null;
  executablePath: string;
  linkedId: number | null;
};
export type RunningGamesDisplaySnapshot =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: { games: RunningGame[]; incomplete: boolean; uncertainGameIds: string[] } };

let displaySnapshot: RunningGamesDisplaySnapshot = { status: "loading" };
let sharedStatus: RunningGamesStatus = { status: "loading" };
const sharedListeners = new Set<() => void>();
let sharedRequest: Promise<void> | undefined;
let stopShared: (() => void) | undefined;
let sharedSession = 0;

function subscribeShared(listener: () => void) {
  sharedListeners.add(listener);
  return () => {
    sharedListeners.delete(listener);
  };
}

export function useRunningGames(): RunningGamesStatus {
  return useSyncExternalStore(subscribeShared, () => sharedStatus);
}

export function useRunningGamesSnapshot(): RunningGamesDisplaySnapshot {
  return useSyncExternalStore(subscribeShared, () => displaySnapshot);
}

function sameGameIds(left: ReadonlySet<string>, right: ReadonlySet<string>): boolean {
  return left.size === right.size && [...left].every((id) => right.has(id));
}

function sameDisplaySnapshot(left: RunningGamesDisplaySnapshot, right: RunningGamesDisplaySnapshot): boolean {
  if (left.status !== right.status) return false;
  if (left.status === "loading") return true;
  if (left.status === "error") return right.status === "error" && left.error === right.error;
  if (right.status !== "loaded") return false;
  return (
    left.result.incomplete === right.result.incomplete &&
    sameGameIds(new Set(left.result.uncertainGameIds), new Set(right.result.uncertainGameIds)) &&
    left.result.games.length === right.result.games.length &&
    left.result.games.every((game, index) => {
      const next = right.result.games[index];
      return (
        game.gameId === next.gameId &&
        game.title === next.title &&
        game.executablePath === next.executablePath &&
        game.linkedId === next.linkedId
      );
    })
  );
}

export function refreshRunningGames(): Promise<void> {
  if (sharedRequest) return sharedRequest;
  const session = sharedSession;
  sharedRequest = (async () => {
    let next: RunningGamesDisplaySnapshot;
    try {
      next = await invoke<RunningGamesDisplaySnapshot>("get_running_games");
    } catch (error) {
      console.error("Failed to retrieve shared running games:", error);
      next = { status: "error", error: error === "unsupported_platform" ? error : "running_games_error" };
    }
    if (session !== sharedSession) return;
    if (sameDisplaySnapshot(displaySnapshot, next)) return;
    displaySnapshot = next;
    if (next.status === "loaded") {
      const gameIds = new Set(next.result.games.map((game) => game.gameId));
      updateRetainedRunningGames(gameIds, new Set(next.result.uncertainGameIds));
      if (sharedStatus.status !== "loaded" || !sameGameIds(sharedStatus.gameIds, gameIds)) {
        sharedStatus = { status: "loaded", gameIds };
      }
    } else if (sharedStatus.status !== next.status) {
      sharedStatus = { status: next.status };
    }
    for (const listener of sharedListeners) listener();
  })().finally(() => {
    if (session === sharedSession) sharedRequest = undefined;
  });
  return sharedRequest;
}

export function disposeRunningGames() {
  sharedSession++;
  stopShared?.();
  stopShared = undefined;
  sharedRequest = undefined;
}

/**
 * The backend reports when the running games or their foreground order change, so they are read then; the
 * periodic read only covers a missed report.
 */
const runningGamesRefreshInterval = 10_000;

export async function initializeRunningGames() {
  disposeRunningGames();
  const session = sharedSession;
  displaySnapshot = { status: "loading" };
  sharedStatus = { status: "loading" };
  updateRetainedRunningGames(new Set(), new Set());
  let markReady = () => {};
  const ready = new Promise<void>((resolve) => {
    markReady = resolve;
  });
  const stop = watchBackendChanges(
    "running-games-changed",
    async () => {
      await refreshRunningGames();
      if (session !== sharedSession) return true;
      if (displaySnapshot.status !== "loading") markReady();
      // A temporary error and the first results are read again soon, even if no change is reported.
      return (
        displaySnapshot.status === "loaded" ||
        (displaySnapshot.status === "error" && displaySnapshot.error === "unsupported_platform")
      );
    },
    { refreshMs: runningGamesRefreshInterval },
  );
  stopShared = () => {
    stop();
    markReady();
  };
  await ready;
}

export type RunningGamesStatus =
  { status: "loading" } | { status: "error" } | { status: "loaded"; gameIds: ReadonlySet<string> };

let retainedRunningGames: ReadonlySet<string> = new Set();
const retainedListeners = new Set<() => void>();

export function updateRetainedRunningGames(confirmed: ReadonlySet<string>, uncertain: ReadonlySet<string>) {
  const next = new Set([...confirmed, ...[...retainedRunningGames].filter((id) => uncertain.has(id))]);
  if (next.size === retainedRunningGames.size && [...next].every((id) => retainedRunningGames.has(id))) return;
  retainedRunningGames = next;
  for (const listener of retainedListeners) listener();
}

export function getRetainedRunningGames(): ReadonlySet<string> {
  return retainedRunningGames;
}

export function useRetainedRunningGames(): ReadonlySet<string> {
  return useSyncExternalStore((listener) => {
    retainedListeners.add(listener);
    return () => {
      retainedListeners.delete(listener);
    };
  }, getRetainedRunningGames);
}
