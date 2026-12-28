import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Loads state that the backend reports changes of: now, whenever it emits `event` (or any of several events), and when
 * the page is shown again.
 * A failed load is retried after `retryMs`. Without the event, it polls every `retryMs` instead.
 * With `refreshMs`, it also loads that often while the page is visible, in case a change was not reported.
 * With `reloadOnFocus`, it also loads whenever the window regains focus.
 * `load` resolves to whether it succeeded; a change reported during a load runs it again afterwards.
 * Returns a function that stops watching.
 */
export function watchBackendChanges(
  event: string | readonly string[],
  load: () => Promise<boolean>,
  {
    retryMs = 1000,
    refreshMs,
    reloadOnFocus = false,
  }: { retryMs?: number; refreshMs?: number; reloadOnFocus?: boolean } = {},
): () => void {
  let stopped = false;
  let loading = false;
  let pending = false;
  const unlisten: UnlistenFn[] = [];
  let retry: number | undefined;
  let polling: number | undefined;
  const refresh =
    refreshMs === undefined
      ? undefined
      : window.setInterval(() => {
          if (document.visibilityState === "visible" && polling === undefined) void run();
        }, refreshMs);

  async function run() {
    if (stopped) return;
    if (loading) {
      pending = true;
      return;
    }
    loading = true;
    pending = false;
    window.clearTimeout(retry);
    retry = undefined;
    let succeeded: boolean;
    try {
      succeeded = await load();
    } finally {
      loading = false;
    }
    if (stopped) return;
    if (pending) void run();
    else if (!succeeded && polling === undefined) retry = window.setTimeout(() => void run(), retryMs);
  }

  function onVisibilityChange() {
    if (document.visibilityState === "visible") void run();
  }
  document.addEventListener("visibilitychange", onVisibilityChange);
  function onFocus() {
    void run();
  }
  if (reloadOnFocus) window.addEventListener("focus", onFocus);

  // Subscribed before the first load, so a change made meanwhile is not missed.
  const events = typeof event === "string" ? [event] : event;
  const subscriptions = events.map((name) =>
    listen(name, () => void run()).then((stop) => {
      if (stopped) void Promise.resolve().then(stop);
      else unlisten.push(stop);
    }),
  );
  Promise.all(subscriptions)
    .then(() => {
      if (!stopped) void run();
    })
    .catch((error: unknown) => {
      if (stopped) return;
      console.error(`Failed to subscribe to ${events.join(", ")}; polling instead:`, error);
      void run();
      polling = window.setInterval(() => void run(), retryMs);
    });

  return () => {
    stopped = true;
    window.clearTimeout(retry);
    window.clearInterval(polling);
    window.clearInterval(refresh);
    document.removeEventListener("visibilitychange", onVisibilityChange);
    window.removeEventListener("focus", onFocus);
    for (const stop of unlisten) void Promise.resolve().then(stop);
  };
}
