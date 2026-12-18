import { useEffect, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";

export type BoxAction = "create" | "restore" | "delete" | "archive" | "retrieve" | "rename" | "lock" | "sync";

/** An operation on a Sandboxie box, kept here so that it goes on when its page is left. */
export type BoxOperation = {
  id: number;
  boxName: string;
  action: BoxAction;
  status: "running" | "done" | "failed";
  /** The translation key of how it ended. */
  message: string | null;
  /** Whether a page of its box showed how it ended, so that the notice elsewhere need not. */
  seen: boolean;
};

type State = { operation: BoxOperation | null; viewed: readonly string[] };

let state: State = { operation: null, viewed: [] };
let nextId = 1;
const listeners = new Set<() => void>();

function update(next: Partial<State>) {
  state = { ...state, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function isViewed(boxName: string) {
  return state.viewed.includes(boxName.toLowerCase());
}

/** The operation on a box, if any, and whether a page of its box is open. */
export function useBoxOperationState() {
  return useSyncExternalStore(subscribe, () => state);
}

/** The operation on a box, if any, while a page of `boxName` is open and shows it. */
export function useBoxOperation(boxName: string | null) {
  useEffect(() => {
    if (!boxName) return;
    const name = boxName.toLowerCase();
    const { operation } = state;
    update({
      viewed: [...state.viewed, name],
      operation:
        operation && operation.status !== "running" && operation.boxName.toLowerCase() === name
          ? { ...operation, seen: true }
          : operation,
    });
    return () => {
      const index = state.viewed.indexOf(name);
      if (index >= 0) update({ viewed: state.viewed.filter((_, i) => i !== index) });
    };
  }, [boxName]);
  return useSyncExternalStore(subscribe, () => state.operation);
}

/** The translation key of what an operation on a box is doing. */
export function runningMessage(action: BoxAction) {
  return `games.boxSnapshots.running.${action}`;
}

export function dismissBoxOperation() {
  if (state.operation?.status !== "running") update({ operation: null });
}

/**
 * Runs an operation on a box unless one is running, and returns how it ended, or null if it did
 * not start. `task` returns the translation key of how it went; `errorKey` gives it for a
 * failure. `notify` tells the user how it ended through Windows when Primula is not in front, as
 * it may have been left to run.
 */
export async function runBoxOperation(
  boxName: string,
  action: BoxAction,
  task: () => Promise<string>,
  errorKey: (reason: unknown) => string,
  notify: (message: string) => { title: string; body: string },
): Promise<"done" | "failed" | null> {
  if (state.operation?.status === "running") return null;
  const id = nextId++;
  update({ operation: { id, boxName, action, status: "running", message: null, seen: false } });
  let status: "done" | "failed";
  let message: string;
  try {
    message = await task();
    status = "done";
  } catch (reason) {
    console.error(`Failed to ${action} a box version:`, reason);
    message = errorKey(reason);
    status = "failed";
  }
  update({ operation: { id, boxName, action, status, message, seen: isViewed(boxName) } });
  if (!document.hasFocus()) {
    invoke("notify_box_operation", notify(message)).catch((error: unknown) => {
      console.error("Failed to notify the end of a box operation:", error);
    });
  }
  return status;
}
