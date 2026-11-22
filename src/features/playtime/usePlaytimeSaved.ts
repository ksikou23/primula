import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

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
  return state.revision > previousRevision &&
    (date === null || state.resyncRevision > previousRevision || (state.dateRevisions[date] ?? 0) > previousRevision);
}

export function usePlaytimeSaved(): PlaytimeSaved {
  const [state, setState] = useState<PlaytimeSaved>({
    initialized: false, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0,
  });

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: number | undefined;
    let failed = false;

    function disconnect(stop: UnlistenFn) {
      void Promise.resolve().then(stop).catch((error: unknown) => {
        console.error("Failed to unsubscribe from playtime saves:", error);
      });
    }

    async function connect() {
      try {
        const stop = await listen<string[]>("playtime-saved", (event) => {
          if (!cancelled) setState((current) => recordPlaytimeSave(current, event.payload));
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        setState((current) => {
          const revision = current.revision + (failed ? 1 : 0);
          return {
            ...current,
            initialized: true,
            error: false,
            revision,
            resyncRevision: failed ? revision : current.resyncRevision,
          };
        });
      } catch (error) {
        if (!cancelled) {
          console.error("Failed to subscribe to playtime saves:", error);
          failed = true;
          setState((current) => ({ ...current, initialized: true, error: true }));
          retry = window.setTimeout(() => void connect(), 10_000);
        }
      }
    }

    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) window.clearTimeout(retry);
      if (unlisten) disconnect(unlisten);
    };
  }, []);

  return state;
}
