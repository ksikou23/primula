import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function useGameLaunch(gameId: string) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busyRef = useRef(false);

  async function launch() {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await invoke("launch_game", { gameId });
    } catch (reason) {
      console.error("Failed to launch or show game:", reason);
      setError(
        reason === "running_check_error"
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
                    : reason === "not_found"
                      ? "games.launchNotFound"
                      : "games.launchError",
      );
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return { busy, error, launch };
}
