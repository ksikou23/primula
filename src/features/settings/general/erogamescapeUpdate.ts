import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { invalidateThumbnailCache, prefetchThumbnails } from "../../games/thumbnailRequests.ts";

type UpdateStatus = {
  status: "idle" | "running" | "success" | "failed";
  stage: "preparing" | "games" | "brands" | "vndb";
  completed: number;
  total: number;
  generation: number;
  erogamescapeFailed: boolean;
  vndbWaiting: boolean;
  vndbCountsReady: boolean;
  vndbFound: number;
  vndbMissing: number;
  vndbInvalid: number;
  vndbFailed: number;
  vndbUnprocessed: number;
};

type Snapshot = {
  update: UpdateStatus;
  ready: boolean;
  starting: boolean;
  statusError: boolean;
  startTimeout: boolean;
  startError: boolean;
  operationError: boolean;
  vndbLinkNotice: "not_found" | "invalid_id" | "failed" | null;
  vndbUpdateError: boolean;
  pending: number;
};

let snapshot: Snapshot = {
  update: {
    status: "idle",
    stage: "preparing",
    completed: 0,
    total: 0,
    generation: 0,
    erogamescapeFailed: false,
    vndbWaiting: false,
    vndbCountsReady: false,
    vndbFound: 0,
    vndbMissing: 0,
    vndbInvalid: 0,
    vndbFailed: 0,
    vndbUnprocessed: 0,
  },
  ready: false,
  starting: false,
  statusError: false,
  startTimeout: false,
  startError: false,
  operationError: false,
  vndbLinkNotice: null,
  vndbUpdateError: false,
  pending: 0,
};
const listeners = new Set<() => void>();
let statusRequest: Promise<UpdateStatus | null> | null = null;
let startToken = 0;
let startingGeneration = 0;
let startTimer: ReturnType<typeof setTimeout> | undefined;
let recoveryToken: number | null = null;
let invalidatedGeneration = 0;
let noticedVndbFailureGeneration = 0;
let operationRevision = 0;

function set(patch: Partial<Snapshot>) {
  snapshot = { ...snapshot, ...patch };
  for (const listener of listeners) listener();
}

export function useErogamescapeUpdate() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    () => snapshot,
  );
}

export function getErogamescapeUpdateSnapshot() {
  return snapshot;
}

function changePending(delta: number, failed = false) {
  operationRevision += 1;
  set({
    pending: snapshot.pending + delta,
    update: { ...snapshot.update, vndbWaiting: false },
    ...(failed ? { operationError: true } : {}),
  });
}

/**
 * Tracks a registration, deletion or link while it runs. A failure shows the shared error notice
 * unless `reportFailure` is false, for a caller that shows every failure itself.
 */
export function trackErogamescapeOperation<T>(
  action: () => Promise<T>,
  { reportFailure = true }: { reportFailure?: boolean } = {},
): Promise<T> {
  if (snapshot.starting || snapshot.update.status === "running") return Promise.reject("update_in_progress");
  changePending(1);
  let result: Promise<T>;
  try {
    result = action();
  } catch (error) {
    changePending(-1, reportFailure);
    throw error;
  }
  void result.then(
    () => changePending(-1),
    () => changePending(-1, reportFailure),
  );
  return result;
}

export function refreshErogamescapeUpdateStatus(): Promise<UpdateStatus | null> {
  if (statusRequest) return statusRequest;
  statusRequest = (async () => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const revision = operationRevision;
    try {
      const received = await Promise.race([
        invoke<UpdateStatus>("get_erogamescape_update_status"),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error("Update status request timed out")), 10_000);
        }),
      ]);
      const update =
        revision === operationRevision ? received : { ...received, vndbWaiting: snapshot.update.vndbWaiting };
      if (update.generation > invalidatedGeneration && update.status !== "running" && update.status !== "idle") {
        invalidateThumbnailCache();
        prefetchThumbnails();
        invalidatedGeneration = update.generation;
      }
      const starting = snapshot.starting && update.generation <= startingGeneration;
      const newVndbFailure =
        update.status === "failed" &&
        update.stage === "vndb" &&
        !update.erogamescapeFailed &&
        update.generation > noticedVndbFailureGeneration;
      if (newVndbFailure) noticedVndbFailureGeneration = update.generation;
      if (!starting && startTimer !== undefined) {
        clearTimeout(startTimer);
        startTimer = undefined;
      }
      set({
        update,
        ready: true,
        statusError: false,
        vndbUpdateError: snapshot.vndbUpdateError || newVndbFailure,
        starting,
        startTimeout: starting && snapshot.startTimeout,
      });
      return update;
    } catch (error) {
      console.error("Failed to retrieve ErogameScape update status:", error);
      set({ statusError: true });
      return null;
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }
  })().finally(() => {
    statusRequest = null;
  });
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
  void invoke("update_erogamescape", { generation: startingGeneration })
    .then(
      () => undefined,
      (error: unknown) => {
        console.error("Failed to start or complete ErogameScape update:", error);
      },
    )
    .then(async () => {
      if (token !== startToken) return;
      await recoverErogamescapeUpdateStart();
    });
  void refreshErogamescapeUpdateStatus();
}

export function dismissOperationError() {
  set({ operationError: false });
}

export function reportVndbLinkNotice(notice: "not_found" | "invalid_id" | "failed") {
  set({ vndbLinkNotice: notice });
}

export function dismissVndbLinkNotice() {
  set({ vndbLinkNotice: null });
}

export function dismissVndbUpdateError() {
  set({ vndbUpdateError: false });
}
