import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { invalidateThumbnailCache, prefetchThumbnails } from "../../games/thumbnailRequests.ts";

type UpdateStatus = {
  status: "idle" | "running" | "success" | "failed";
  stage: "preparing" | "games" | "brands";
  completed: number;
  total: number;
  generation: number;
};

type Snapshot = {
  update: UpdateStatus;
  ready: boolean;
  starting: boolean;
  statusError: boolean;
  startTimeout: boolean;
  startError: boolean;
  operationError: boolean;
  pending: number;
};

let snapshot: Snapshot = {
  update: { status: "idle", stage: "preparing", completed: 0, total: 0, generation: 0 },
  ready: false, starting: false, statusError: false, startTimeout: false, startError: false, operationError: false, pending: 0,
};
const listeners = new Set<() => void>();
let statusRequest: Promise<UpdateStatus | null> | null = null;
let startToken = 0;
let startingGeneration = 0;
let startTimer: ReturnType<typeof setTimeout> | undefined;
let recoveryToken: number | null = null;
let invalidatedGeneration = 0;

function set(patch: Partial<Snapshot>) {
  snapshot = { ...snapshot, ...patch };
  for (const listener of listeners) listener();
}

export function useErogamescapeUpdate() {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  }, () => snapshot);
}

export function getErogamescapeUpdateSnapshot() {
  return snapshot;
}

export function trackErogamescapeOperation<T>(action: () => Promise<T>): Promise<T> {
  if (snapshot.starting || snapshot.update.status === "running") return Promise.reject("update_in_progress");
  set({ pending: snapshot.pending + 1 });
  let result: Promise<T>;
  try {
    result = action();
  } catch (error) {
    set({ pending: snapshot.pending - 1, operationError: true });
    throw error;
  }
  void result.then(
    () => set({ pending: snapshot.pending - 1 }),
    () => set({ pending: snapshot.pending - 1, operationError: true }),
  );
  return result;
}

export function refreshErogamescapeUpdateStatus(): Promise<UpdateStatus | null> {
  if (statusRequest) return statusRequest;
  statusRequest = (async () => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const update = await Promise.race([
        invoke<UpdateStatus>("get_erogamescape_update_status"),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error("Update status request timed out")), 10_000);
        }),
      ]);
      if (update.generation > invalidatedGeneration && update.status !== "running" && update.status !== "idle") {
        invalidateThumbnailCache();
        prefetchThumbnails();
        invalidatedGeneration = update.generation;
      }
      const starting = snapshot.starting && update.generation <= startingGeneration;
      if (!starting && startTimer !== undefined) {
        clearTimeout(startTimer);
        startTimer = undefined;
      }
      set({
        update, ready: true, statusError: false,
        starting, startTimeout: starting && snapshot.startTimeout,
      });
      return update;
    } catch (error) {
      console.error("Failed to retrieve ErogameScape update status:", error);
      set({ statusError: true });
      return null;
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }
  })().finally(() => { statusRequest = null; });
  return statusRequest;
}

export async function recoverErogamescapeUpdateStart() {
  const token = startToken;
  if (!snapshot.starting || recoveryToken === token) return;
  const generation = startingGeneration;
  recoveryToken = token;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const fenced = await Promise.race([
      invoke<boolean>("resolve_erogamescape_update_start", { generation }),
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error("Update start recovery timed out")), 10_000);
      }),
    ]);
    if (token !== startToken) return;
    if (fenced) set({ startError: true });
    if (statusRequest) await statusRequest;
    if (token !== startToken) return;
    const update = await refreshErogamescapeUpdateStatus();
    if (token === startToken && fenced && update) {
      if (startTimer !== undefined) clearTimeout(startTimer);
      startTimer = undefined;
      set({ starting: false, startTimeout: false, startError: true });
    }
  } catch (error) {
    console.error("Failed to resolve ErogameScape update start:", error);
    if (token === startToken && snapshot.starting) set({ startTimeout: true });
  } finally {
    if (timer !== undefined) clearTimeout(timer);
    if (recoveryToken === token) recoveryToken = null;
  }
}

export function startErogamescapeUpdate() {
  if (!snapshot.ready || snapshot.pending || snapshot.starting || snapshot.update.status === "running") return;
  const token = ++startToken;
  startingGeneration = snapshot.update.generation;
  set({ starting: true, startTimeout: false, startError: false });
  startTimer = setTimeout(() => {
    startTimer = undefined;
    if (token !== startToken || !snapshot.starting) return;
    set({ startTimeout: true });
    void recoverErogamescapeUpdateStart();
  }, 10_000);
  void invoke("update_erogamescape", { generation: startingGeneration }).then(
    () => undefined,
    (error: unknown) => { console.error("Failed to start or complete ErogameScape update:", error); },
  ).then(async () => {
    if (token !== startToken) return;
    await recoverErogamescapeUpdateStart();
  });
  void refreshErogamescapeUpdateStatus();
}

export function dismissOperationError() {
  set({ operationError: false });
}
