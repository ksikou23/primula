import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { reloadGameData } from "@/gameData";
import { runBoxOperation, useBoxOperation } from "./boxOperation";
import {
  BoxSnapshotProgress,
  boxSnapshotErrorKey,
  type ArchivedSnapshot,
  type RetrievedSnapshot,
} from "./boxSnapshotProgress";

/** Brings back the box of a game that was moved to the archive, from its latest snapshot there. */
export function ArchivedGameRetrieval({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [boxName, setBoxName] = useState<string | null>(null);
  const operation = useBoxOperation(boxName);
  const busy = searching || operation?.status === "running";
  const ownOperation = boxName && operation?.boxName.toLowerCase() === boxName.toLowerCase() ? operation : null;

  async function retrieve() {
    if (busy) return;
    setSearching(true);
    setSearchError(null);
    let latest: ArchivedSnapshot | undefined;
    try {
      const snapshots = await invoke<ArchivedSnapshot[]>("list_archived_snapshots");
      latest = snapshots.find((snapshot) => snapshot.games.some((game) => game.gameId === gameId));
      if (!latest) setSearchError("games.boxSnapshots.errors.not_in_archive");
    } catch (reason) {
      console.error("Failed to find an archived game:", reason);
      setSearchError(boxSnapshotErrorKey(reason, "games.boxSnapshots.retrieveError"));
    } finally {
      setSearching(false);
    }
    if (!latest) return;
    const { boxName: box, id } = latest;
    setBoxName(box);
    await runBoxOperation(
      box,
      "retrieve",
      async () => {
        // A game left unlinked shows that in its details, which replace this once it is retrieved.
        const { unlinkedGameIds } = await invoke<RetrievedSnapshot>("retrieve_archived_snapshot", { snapshotId: id });
        await reloadGameData();
        return unlinkedGameIds.length > 0 ? "games.boxSnapshots.retrievedUnlinked" : "games.boxSnapshots.retrieved";
      },
      (reason) => boxSnapshotErrorKey(reason, "games.boxSnapshots.retrieveError"),
      (message) => ({ title: t("games.boxSnapshots.notificationTitle", { box }), body: t(message) }),
    );
  }

  const error = searchError ?? (ownOperation?.status === "failed" ? ownOperation.message : null);
  return (
    <div className="space-y-2">
      <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.archivedGame")}</p>
      <Button type="button" disabled={busy} onClick={() => void retrieve()}>
        {t("games.boxSnapshots.retrieve")}
      </Button>
      {(searching || ownOperation?.status === "running") && (
        <BoxSnapshotProgress boxName={boxName} message={t("games.boxSnapshots.running.retrieve")} />
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
    </div>
  );
}
