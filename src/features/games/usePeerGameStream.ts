import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

/** Opens a game on another PC in the remote of this PC, to be played through its stream. */
export function usePeerGameStream(gameId: string) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);

  async function open() {
    setBusy(true);
    setError(false);
    try {
      await invoke("open_remote_game", { gameId, name: t("games.peer.deviceName") });
    } catch (reason) {
      console.error("Failed to open a game on another PC:", reason);
      setError(true);
    } finally {
      setBusy(false);
    }
  }

  return { busy, error, open };
}
