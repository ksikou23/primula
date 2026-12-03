import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export function useGameTitlesChanged() {
  const [state, setState] = useState({ initialized: false, revision: 0 });

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: number | undefined;
    let failed = false;

    function disconnect(stop: UnlistenFn) {
      void Promise.resolve()
        .then(stop)
        .catch((error: unknown) => {
          console.error("Failed to unsubscribe from game title changes:", error);
        });
    }

    async function connect() {
      try {
        const stop = await listen("game-titles-changed", () => {
          if (!cancelled) setState((current) => ({ ...current, revision: current.revision + 1 }));
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        setState((current) => ({
          initialized: true,
          revision: current.revision + (failed ? 1 : 0),
        }));
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to game title changes:", error);
        failed = true;
        setState((current) => ({ ...current, initialized: true }));
        retry = window.setTimeout(() => void connect(), 10_000);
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
