import { useEffect } from "react";

/** Keeps the screen awake while active, asking again whenever the page is shown. */
export function useWakeLock(active: boolean) {
  useEffect(() => {
    if (!active || !("wakeLock" in navigator)) return;
    let lock: WakeLockSentinel | null = null;
    let pending = false;
    let disposed = false;
    const request = () => {
      if (pending || document.hidden || (lock && !lock.released)) return;
      pending = true;
      navigator.wakeLock
        .request("screen")
        .then((sentinel) => {
          if (disposed) void sentinel.release();
          else lock = sentinel;
        })
        .catch((reason: unknown) => {
          console.warn("Failed to keep the screen awake:", reason);
        })
        .finally(() => {
          pending = false;
        });
    };
    // The browser releases the lock while the page is hidden, so request it again on return.
    const visibility = () => {
      if (!document.hidden) request();
    };
    request();
    document.addEventListener("visibilitychange", visibility);
    return () => {
      disposed = true;
      document.removeEventListener("visibilitychange", visibility);
      if (lock && !lock.released) void lock.release();
    };
  }, [active]);
}
