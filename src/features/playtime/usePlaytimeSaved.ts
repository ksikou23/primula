import { useSyncExternalStore } from "react";

export type PlaytimeSaved = {
  initialized: boolean;
  error: boolean;
  revision: number;
  dateRevisions: Record<string, number>;
  resyncRevision: number;
};

export function recordPlaytimeSave(state: PlaytimeSaved, dates: string[]): PlaytimeSaved {
  const revision = state.revision + 1;
  const dateRevisions = { ...state.dateRevisions };
  for (const date of dates) dateRevisions[date] = revision;
  return { ...state, revision, dateRevisions };
}

export function historyNeedsUpdate(state: PlaytimeSaved, previousRevision: number, date: string | null): boolean {
  return (
    state.revision > previousRevision &&
    (date === null || state.resyncRevision > previousRevision || (state.dateRevisions[date] ?? 0) > previousRevision)
  );
}

// initializeGameData owns the notification subscription for all screens.
let state: PlaytimeSaved = {
  initialized: false,
  error: false,
  revision: 0,
  dateRevisions: {},
  resyncRevision: 0,
};
const listeners = new Set<() => void>();

function publish(next: PlaytimeSaved) {
  state = next;
  for (const listener of listeners) listener();
}

export function getPlaytimeSaved(): PlaytimeSaved {
  return state;
}

export function resetPlaytimeSaved() {
  publish({ initialized: false, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 });
}

export function notifyPlaytimeSaved(dates: string[]) {
  publish(recordPlaytimeSave(state, dates));
}

export function setPlaytimeSavedConnection(connected: boolean, resync = false) {
  const revision = state.revision + (resync ? 1 : 0);
  publish({
    ...state,
    initialized: true,
    error: !connected,
    revision,
    resyncRevision: resync ? revision : state.resyncRevision,
  });
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function usePlaytimeSaved(): PlaytimeSaved {
  return useSyncExternalStore(subscribe, getPlaytimeSaved);
}
