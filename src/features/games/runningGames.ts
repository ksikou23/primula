import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

type RunningGamesSnapshot =
  | { status: "loading" }
  | { status: "error"; error: string }
  | { status: "loaded"; result: { games: { gameId: string }[]; incomplete: boolean; uncertainGameIds: string[] } };

export type RunningGamesStatus =
  | { status: "loading" }
  | { status: "error" }
  | { status: "loaded"; gameIds: ReadonlySet<string> };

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
    return () => { retainedListeners.delete(listener); };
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
      if (current.gameIds.size === next.gameIds.size &&
        [...next.gameIds].every((id) => currentIds.has(id))) return;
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
