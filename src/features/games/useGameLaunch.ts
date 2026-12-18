import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

const REMINDER_POLL_MS = 500;
const REMINDER_WAIT_MS = 10 * 60 * 1000;

function launchErrorKey(reason: unknown) {
  return reason === "running_check_error"
    ? "games.runningCheckError"
    : reason === "focus_error"
      ? "games.focusError"
      : reason === "launch_cancelled"
        ? "games.launchCancelled"
        : reason === "launch_in_progress"
          ? "games.launchInProgress"
          : reason === "sandboxie_disabled"
            ? "games.sandboxieDisabled"
            : reason === "sandboxie_launch_error"
              ? "games.sandboxieLaunchError"
              : reason === "sandboxie_reminder"
                ? "games.sandboxieReminderTimeout"
                : reason === "box_snapshot_busy"
                  ? "games.boxSnapshotBusy"
                  : reason === "game_archived"
                    ? "games.gameArchived"
                    : reason === "not_found"
                      ? "games.launchNotFound"
                      : "games.launchError";
}

export function useGameLaunch(gameId: string) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const busyRef = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  /** Waits until the Sandboxie support reminder has closed; false if it stays open too long. */
  async function waitForReminderToClose() {
    const deadline = Date.now() + REMINDER_WAIT_MS;
    while (mounted.current && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, REMINDER_POLL_MS));
      if (!(await invoke<boolean>("is_sandboxie_reminder_open"))) return true;
    }
    return false;
  }

  async function launch() {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      for (;;) {
        try {
          await invoke("launch_game", { gameId });
          break;
        } catch (reason) {
          // A sandboxed game does not start while the support reminder is open, so the
          // launch is repeated once it has been closed.
          if (reason !== "sandboxie_reminder") throw reason;
          if (!mounted.current) return;
          setNotice("games.sandboxieReminder");
          const closed = await waitForReminderToClose();
          if (!mounted.current) return;
          setNotice(null);
          if (!closed) throw reason;
        }
      }
    } catch (reason) {
      console.error("Failed to launch or show game:", reason);
      if (mounted.current) setError(launchErrorKey(reason));
    } finally {
      busyRef.current = false;
      if (mounted.current) {
        setBusy(false);
        setNotice(null);
      }
    }
  }

  return { busy, error, notice, launch };
}
