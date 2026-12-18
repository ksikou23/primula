import { useEffect, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { reloadGameData } from "@/gameData";
import {
  BoxSnapshotProgress,
  boxSnapshotErrorKey,
  formatSize,
  type ArchivedSnapshot,
  type RetrievedSnapshot,
} from "@/features/games/boxSnapshotProgress";

type Confirm = { action: "retrieve" | "deleteArchived"; snapshot: ArchivedSnapshot };

/** The snapshots in the archive folder, to bring a box back to this PC or to delete it there. */
export function SandboxieArchives() {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const [snapshots, setSnapshots] = useState<ArchivedSnapshot[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [running, setRunning] = useState<Confirm | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });

  async function load() {
    try {
      setSnapshots(await invoke<ArchivedSnapshot[]>("list_archived_snapshots"));
      setLoadError(null);
    } catch (reason) {
      console.error("Failed to load archived snapshots:", reason);
      setLoadError(boxSnapshotErrorKey(reason, "games.boxSnapshots.archiveLoadError"));
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function confirmAction() {
    if (!confirm || running) return;
    const current = confirm;
    setConfirm(null);
    setRunning(current);
    setError(null);
    setDone(null);
    try {
      if (current.action === "retrieve") {
        const { unlinkedGameIds } = await invoke<RetrievedSnapshot>("retrieve_archived_snapshot", {
          snapshotId: current.snapshot.id,
        });
        await reloadGameData();
        setDone(unlinkedGameIds.length > 0 ? "games.boxSnapshots.retrievedUnlinked" : "games.boxSnapshots.retrieved");
      } else {
        await invoke("delete_archived_snapshot", { snapshotId: current.snapshot.id });
        setDone("games.boxSnapshots.deleted");
      }
    } catch (reason) {
      console.error(`Failed to ${current.action} an archived snapshot:`, reason);
      setError(
        boxSnapshotErrorKey(
          reason,
          current.action === "retrieve" ? "games.boxSnapshots.retrieveError" : "games.boxSnapshots.deleteError",
        ),
      );
    } finally {
      setRunning(null);
      await load();
    }
  }

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-sm font-semibold">{t("games.boxSnapshots.archiveList")}</h3>
        <Button type="button" variant="outline" size="sm" disabled={running !== null} onClick={() => void load()}>
          {t("games.boxSnapshots.reload")}
        </Button>
      </div>
      {loadError && (
        <p role="alert" className="text-sm text-destructive">
          {t(loadError)}
        </p>
      )}
      {running && (
        <BoxSnapshotProgress
          boxName={running.snapshot.boxName}
          message={t(`games.boxSnapshots.running.${running.action === "retrieve" ? "retrieve" : "delete"}`)}
        />
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
      {done && !error && <p className="text-sm text-muted-foreground">{t(done)}</p>}
      {snapshots && snapshots.length === 0 && (
        <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.archiveEmpty")}</p>
      )}
      {snapshots && snapshots.length > 0 && (
        <ul className="divide-y divide-border rounded-md border border-border">
          {snapshots.map((snapshot) => (
            <li key={snapshot.id} className="flex items-center gap-2 p-2">
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm font-medium">
                  {snapshot.games.map((game) => game.title).join(t("games.boxSnapshots.separator")) || snapshot.boxName}
                </p>
                <p className="text-xs text-muted-foreground">
                  {snapshot.label} · {snapshot.boxName} · {dateFormat.format(new Date(snapshot.createdAt))} ·{" "}
                  {formatSize(snapshot.size, locale)}
                </p>
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running !== null}
                onClick={() => setConfirm({ action: "retrieve", snapshot })}
              >
                {t("games.boxSnapshots.retrieve")}
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running !== null}
                onClick={() => setConfirm({ action: "deleteArchived", snapshot })}
              >
                {t("games.boxSnapshots.delete")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <AlertDialog.Root
        open={confirm !== null}
        onOpenChange={(open) => {
          if (!open) setConfirm(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            {confirm && (
              <>
                <AlertDialog.Title className="text-lg font-semibold">
                  {t(`games.boxSnapshots.${confirm.action}ConfirmTitle`, { label: confirm.snapshot.label })}
                </AlertDialog.Title>
                <AlertDialog.Description className="text-sm text-muted-foreground">
                  {t(`games.boxSnapshots.${confirm.action}ConfirmDescription`, { box: confirm.snapshot.boxName })}
                </AlertDialog.Description>
                <div className="flex justify-end gap-2">
                  <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                    {t("common.cancel")}
                  </AlertDialog.Close>
                  <Button
                    type="button"
                    variant={confirm.action === "retrieve" ? "default" : "destructive"}
                    onClick={() => void confirmAction()}
                  >
                    {t(`games.boxSnapshots.${confirm.action === "retrieve" ? "retrieve" : "delete"}`)}
                  </Button>
                </div>
              </>
            )}
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </div>
  );
}
