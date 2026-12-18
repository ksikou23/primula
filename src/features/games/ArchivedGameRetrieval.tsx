import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { reloadGameData } from "@/gameData";
import {
  BoxSnapshotProgress,
  boxSnapshotErrorKey,
  type ArchivedSnapshot,
  type RetrievedSnapshot,
} from "./boxSnapshotProgress";

/** Brings back the box of a game that was moved to the archive, from its latest snapshot there. */
export function ArchivedGameRetrieval({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const [running, setRunning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function retrieve() {
    if (running !== null) return;
    setRunning("");
    setError(null);
    try {
      const snapshots = await invoke<ArchivedSnapshot[]>("list_archived_snapshots");
      const latest = snapshots.find((snapshot) => snapshot.games.some((game) => game.gameId === gameId));
      if (!latest) {
        setError("games.boxSnapshots.errors.not_in_archive");
        return;
      }
      setRunning(latest.boxName);
      // A game left unlinked shows that in its details, which replace this once it is retrieved.
      await invoke<RetrievedSnapshot>("retrieve_archived_snapshot", { snapshotId: latest.id });
      await reloadGameData();
    } catch (reason) {
      console.error("Failed to retrieve an archived game:", reason);
      setError(boxSnapshotErrorKey(reason, "games.boxSnapshots.retrieveError"));
    } finally {
      setRunning(null);
    }
  }

  return (
    <div className="space-y-2">
      <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.archivedGame")}</p>
      <Button type="button" disabled={running !== null} onClick={() => void retrieve()}>
        {t("games.boxSnapshots.retrieve")}
      </Button>
      {running !== null && (
        <BoxSnapshotProgress boxName={running || null} message={t("games.boxSnapshots.running.retrieve")} />
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
    </div>
  );
}
