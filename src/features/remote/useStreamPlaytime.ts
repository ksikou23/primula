import { useEffect, useState } from "react";
import { parseStreamPlaytime, post, type StreamPlaytime } from "./sessionApi";

const REFRESH_MS = 60_000;

/**
 * The playtime of the streamed game while active, read again every minute. A failed read keeps the last value, and
 * unlike the user's own actions it does not leave the game for the lock or pairing screen.
 */
export function useStreamPlaytime(active: boolean): StreamPlaytime | null {
  const [playtime, setPlaytime] = useState<StreamPlaytime | null>(null);
  useEffect(() => {
    if (!active) return;
    let request: AbortController | undefined;
    const load = async () => {
      if (document.hidden) return;
      request?.abort();
      const { signal } = (request = new AbortController());
      try {
        const response = await post("/api/game/current", {}, signal);
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const value = parseStreamPlaytime(await response.json());
        if (!signal.aborted) setPlaytime(value);
      } catch (reason) {
        if (!signal.aborted) console.error("Failed to read the streamed game's playtime:", reason);
      }
    };
    void load();
    const timer = window.setInterval(() => void load(), REFRESH_MS);
    const visibility = () => void load();
    document.addEventListener("visibilitychange", visibility);
    return () => {
      request?.abort();
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visibility);
      setPlaytime(null);
    };
  }, [active]);
  return playtime;
}
