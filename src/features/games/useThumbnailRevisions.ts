import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Gives the revision of a game's thumbnail, which changes when the thumbnail has to be read again. */
export function useThumbnailRevisions(): (gameId: string) => string {
  const [revisions, setRevisions] = useState<Record<string, number>>({});
  const [resync, setResync] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: number | undefined;
    let failed = false;

    function disconnect(stop: UnlistenFn) {
      void Promise.resolve()
        .then(stop)
        .catch((error: unknown) => {
          console.error("Failed to unsubscribe from thumbnail updates:", error);
        });
    }

    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          setRevisions((current) => {
            const next = { ...current };
            for (const id of payload) next[id] = (next[id] ?? 0) + 1;
            return next;
          });
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        if (failed) setResync((current) => current + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to thumbnail updates:", error);
        failed = true;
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

  return (gameId) => `${resync}-${revisions[gameId] ?? 0}`;
}
