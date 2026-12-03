import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

type RunningGamesSnapshot =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: { games: { gameId: string }[]; incomplete: boolean; uncertainGameIds: string[] } };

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

export async function initializeRunningGames() {
  disposeRunningGames();
  const session = sharedSession;
  displaySnapshot = { status: "loading" };
  sharedStatus = { status: "loading" };
  updateRetainedRunningGames(new Set(), new Set());
  function visible() {
    if (document.visibilityState === "visible") void refreshRunningGames();
  }
  const timer = window.setInterval(() => void refreshRunningGames(), 1000);
  document.addEventListener("visibilitychange", visible);
  stopShared = () => {
    window.clearInterval(timer);
    document.removeEventListener("visibilitychange", visible);
  };
  do {
    await refreshRunningGames();
    if (displaySnapshot.status !== "loading" || session !== sharedSession) return;
    await new Promise((resolve) => window.setTimeout(resolve, 100));
  } while (session === sharedSession);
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

export function watchRunningGames(
  onChange: (status: RunningGamesStatus) => void,
  onSnapshot?: (gameIds: ReadonlySet<string>, incomplete: boolean, uncertainGameIds: ReadonlySet<string>) => void,
): () => void {
  let cancelled = false;
  let loading = false;
  let failed = false;
  let current: RunningGamesStatus = { status: "loading" };

  function update(next: RunningGamesStatus) {
    if (current.status === next.status) {
      if (current.status !== "loaded" || next.status !== "loaded") return;
      const currentIds = current.gameIds;
      if (current.gameIds.size === next.gameIds.size && [...next.gameIds].every((id) => currentIds.has(id))) return;
    }
    current = next;
    onChange(next);
  }

  function reportFailure(error: unknown) {
    if (!failed) console.error("Failed to retrieve running games for game list:", error);
    failed = true;
    update({ status: "error" });
  }

  async function refresh() {
    if (cancelled || loading) return;
    loading = true;
    let snapshot: RunningGamesSnapshot;
    try {
      snapshot = await invoke<RunningGamesSnapshot>("get_running_games_snapshot");
    } catch (error) {
      if (!cancelled) reportFailure(error);
      return;
    } finally {
      loading = false;
    }
    if (cancelled) return;
    if (snapshot.status === "error") {
      reportFailure(snapshot.error);
    } else if (snapshot.status === "loading") {
      update({ status: "loading" });
    } else {
      failed = false;
      const gameIds = new Set(snapshot.result.games.map((game) => game.gameId));
      onSnapshot?.(gameIds, snapshot.result.incomplete, new Set(snapshot.result.uncertainGameIds));
      update({ status: "loaded", gameIds });
    }
  }

  void refresh();
  const timer = window.setInterval(() => void refresh(), 1000);
  function onVisibilityChange() {
    if (document.visibilityState === "visible") void refresh();
  }
  document.addEventListener("visibilitychange", onVisibilityChange);
  return () => {
    cancelled = true;
    window.clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
