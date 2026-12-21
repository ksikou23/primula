import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { boxSnapshotErrorKey } from "./boxSnapshotProgress";
import { syncBoxBeforeLaunch } from "./boxSync";

const REMINDER_POLL_MS = 500;
const REMINDER_WAIT_MS = 10 * 60 * 1000;

export function launchErrorKey(reason: unknown) {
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
                    : reason === "box_versions_diverged"
                      ? "games.boxVersionsDiverged"
                      : reason === "not_found"
                        ? "games.launchNotFound"
                        : boxSnapshotErrorKey(reason, "games.launchError");
}

/** Waits until the Sandboxie support reminder has closed; false if it stays open too long. */
async function waitForReminderToClose(isActive: () => boolean) {
  const deadline = Date.now() + REMINDER_WAIT_MS;
  while (isActive() && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, REMINDER_POLL_MS));
    if (!(await invoke<boolean>("is_sandboxie_reminder_open"))) return true;
  }
  return false;
}

/**
 * Starts a game, or brings it forward when it runs, bringing its box up to date first.
 * Throws the reason it could not; `isActive` turning false stops waiting without starting it.
 */
export async function launchGame(
  gameId: string,
  t: TFunction,
  { isActive, onNotice }: { isActive: () => boolean; onNotice: (key: string | null) => void },
) {
  if (!(await syncBoxBeforeLaunch(gameId, t))) return;
  for (;;) {
    try {
      await invoke("launch_game", { gameId });
      return;
    } catch (reason) {
      // A sandboxed game does not start while the support reminder is open, so the
      // launch is repeated once it has been closed.
      if (reason !== "sandboxie_reminder") throw reason;
      if (!isActive()) return;
      onNotice("games.sandboxieReminder");
      const closed = await waitForReminderToClose(isActive);
      if (!isActive()) return;
      onNotice(null);
      if (!closed) throw reason;
    }
  }
}

export function useGameLaunch(gameId: string) {
  const { t } = useTranslation();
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

  async function launch() {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await launchGame(gameId, t, {
        isActive: () => mounted.current,
        onNotice: (key) => {
          if (mounted.current) setNotice(key);
        },
      });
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
