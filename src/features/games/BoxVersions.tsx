import { useEffect, useId, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Lock, LockOpen, Pencil } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { reloadGameData, useGameData } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";
import {
  BoxSnapshotProgress,
  boxSnapshotErrorKey,
  type BoxSnapshot,
  type RetrievedSnapshot,
} from "./boxSnapshotProgress";
import { runBoxOperation, runningMessage, useBoxOperation, type BoxAction } from "./boxOperation";
import { SnapshotTree } from "./SnapshotTree";

type BoxVersionList = {
  boxName: string;
  gameIds: string[];
  present: boolean;
  current: string | null;
  snapshots: BoxSnapshot[];
};
type SnapshotAction = "restore" | "delete" | "retrieve";
type Confirm = { action: SnapshotAction; snapshot: BoxSnapshot } | { action: "archive" };

const MAX_LABEL_LENGTH = 100;

/**
 * The versions of a Sandboxie box in the snapshot folder, to save the box, bring it back to one
 * of them, or take it off this PC and retrieve it again. `gameId` is a game launched in the box, for
 * the operations that go through a game.
 */
export function BoxVersions({ gameId, boxName }: { gameId: string; boxName: string }) {
  const { t } = useTranslation();
  const { data } = useGameData();
  const { sandboxie } = useSettingsSnapshot();
  const [list, setList] = useState<BoxVersionList | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [labelError, setLabelError] = useState<string | null>(null);
  const operation = useBoxOperation(boxName);
  // Sandboxie boxes are worked on one at a time, so another box's operation holds this one too.
  const busy = operation?.status === "running";
  const ownOperation = operation?.boxName.toLowerCase() === boxName.toLowerCase() ? operation : null;
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [renaming, setRenaming] = useState<BoxSnapshot | null>(null);
  const [newLabel, setNewLabel] = useState("");
  const renameId = useId();
  const labelId = useId();

  async function load() {
    try {
      setList(await invoke<BoxVersionList>("list_box_versions", { boxName }));
      setLoadError(null);
    } catch (reason) {
      console.error("Failed to load box versions:", reason);
      setLoadError(boxSnapshotErrorKey(reason, "games.boxSnapshots.loadError"));
    }
  }

  useEffect(() => {
    setList(null);
    setLabelError(null);
    void load();
    // A version saved by itself when the games in the box end.
    const unlisten = listen<string>("box-versions-changed", (event) => {
      if (event.payload.toLowerCase() === boxName.toLowerCase()) void load();
    });
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [boxName]);

  // Also when it ends after this page was left and opened again.
  const ended = ownOperation !== null && ownOperation.status !== "running";
  useEffect(() => {
    if (ended) void load();
  }, [ended, ownOperation?.id]);

  function run(action: BoxAction, task: () => Promise<string>) {
    if (busy) return;
    setLabelError(null);
    void runBoxOperation(
      boxName,
      action,
      task,
      (reason) => boxSnapshotErrorKey(reason, `games.boxSnapshots.${action}Error`),
      (message) => ({ title: t("games.boxSnapshots.notificationTitle", { box: boxName }), body: t(message) }),
    );
  }

  function create() {
    const trimmed = label.trim();
    if (!trimmed) {
      setLabelError("games.boxSnapshots.errors.invalid_label");
      return;
    }
    run("create", async () => {
      await invoke("create_box_snapshot", { gameId, label: trimmed });
      setLabel("");
      return "games.boxSnapshots.created";
    });
  }

  function startRename(version: BoxSnapshot) {
    setRenaming(version);
    setNewLabel(version.automatic ? "" : version.label);
  }

  function rename() {
    if (!renaming) return;
    const trimmed = newLabel.trim();
    if (!trimmed) return;
    const snapshotId = renaming.id;
    setRenaming(null);
    run("rename", async () => {
      await invoke("rename_box_snapshot", { snapshotId, label: trimmed });
      return "games.boxSnapshots.renamed";
    });
  }

  function toggleLock(version: BoxSnapshot) {
    const locked = !version.locked;
    run("lock", async () => {
      await invoke("set_box_snapshot_locked", { snapshotId: version.id, locked });
      return locked ? "games.boxSnapshots.locked" : "games.boxSnapshots.unlocked";
    });
  }

  function confirmAction() {
    if (!confirm) return;
    setConfirm(null);
    if (confirm.action === "archive") {
      run("archive", async () => {
        await invoke("archive_box", { gameId, label: t("games.boxSnapshots.archiveLabel") });
        await reloadGameData();
        return "games.boxSnapshots.archived";
      });
      return;
    }
    const { action, snapshot } = confirm;
    run(action, async () => {
      switch (action) {
        case "restore":
          await invoke("restore_box_snapshot", { gameId, snapshotId: snapshot.id });
          return "games.boxSnapshots.restored";
        case "delete":
          await invoke("delete_box_snapshot", { snapshotId: snapshot.id });
          return "games.boxSnapshots.deleted";
        case "retrieve": {
          const { unlinkedGameIds } = await invoke<RetrievedSnapshot>("retrieve_archived_snapshot", {
            snapshotId: snapshot.id,
          });
          await reloadGameData();
          return unlinkedGameIds.length > 0 ? "games.boxSnapshots.retrievedUnlinked" : "games.boxSnapshots.retrieved";
        }
      }
    });
  }

  const otherGames = (list?.gameIds ?? [])
    .filter((id) => id !== gameId)
    .map((id) => data?.gamesById.get(id)?.title ?? id);

  function snapshotButton(action: SnapshotAction, snapshot: BoxSnapshot, text: string) {
    return (
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={busy}
        onClick={() => setConfirm({ action, snapshot })}
      >
        {text}
      </Button>
    );
  }

  return (
    <div className="space-y-4">
      {loadError && (
        <p role="alert" className="text-sm text-destructive">
          {t(loadError)}
        </p>
      )}
      {list && (
        <>
          <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.description", { box: list.boxName })}</p>
          {otherGames.length > 0 && (
            <p className="text-sm text-muted-foreground">
              {t("games.boxSnapshots.sharedBox", { games: otherGames.join(t("games.boxSnapshots.separator")) })}
            </p>
          )}
          {list.present ? (
            <div className="space-y-1">
              <label htmlFor={labelId} className="text-sm">
                {t("games.boxSnapshots.label")}
              </label>
              <div className="flex gap-2">
                <Input
                  id={labelId}
                  value={label}
                  maxLength={MAX_LABEL_LENGTH}
                  placeholder={t("games.boxSnapshots.labelPlaceholder")}
                  disabled={busy}
                  onChange={(event) => setLabel(event.currentTarget.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      create();
                    }
                  }}
                />
                <Button type="button" disabled={busy} onClick={create}>
                  {t("games.boxSnapshots.create")}
                </Button>
              </div>
              <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.createDescription")}</p>
              <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.autoSaveDescription")}</p>
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.boxAbsent", { box: list.boxName })}</p>
          )}
          {ownOperation?.status === "running" && (
            <BoxSnapshotProgress boxName={list.boxName} message={t(runningMessage(ownOperation.action))} />
          )}
          {labelError && (
            <p role="alert" className="text-sm text-destructive">
              {t(labelError)}
            </p>
          )}
          {!labelError && ownOperation?.status === "failed" && ownOperation.message && (
            <p role="alert" className="text-sm text-destructive">
              {t(ownOperation.message)}
            </p>
          )}
          {!labelError && ownOperation?.status === "done" && ownOperation.message && (
            <p className="text-sm text-muted-foreground">{t(ownOperation.message)}</p>
          )}
          {list.snapshots.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.empty")}</p>
          ) : (
            <SnapshotTree
              snapshots={list.snapshots}
              current={list.current}
              actions={(version) => {
                return (
                  <>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      disabled={busy}
                      aria-label={t("games.boxSnapshots.rename")}
                      title={t("games.boxSnapshots.rename")}
                      onClick={() => startRename(version)}
                    >
                      <Pencil aria-hidden="true" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      disabled={busy}
                      aria-label={t(version.locked ? "games.boxSnapshots.unlock" : "games.boxSnapshots.lock")}
                      title={t(version.locked ? "games.boxSnapshots.unlock" : "games.boxSnapshots.lock")}
                      onClick={() => toggleLock(version)}
                    >
                      {version.locked ? <LockOpen aria-hidden="true" /> : <Lock aria-hidden="true" />}
                    </Button>
                    {list.present && snapshotButton("restore", version, t("games.boxSnapshots.restore"))}
                    {!list.present && snapshotButton("retrieve", version, t("games.boxSnapshots.retrieve"))}
                    {version.locked ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled
                        title={t("games.boxSnapshots.deleteLocked")}
                      >
                        {t("games.boxSnapshots.delete")}
                      </Button>
                    ) : (
                      snapshotButton("delete", version, t("games.boxSnapshots.delete"))
                    )}
                  </>
                );
              }}
            />
          )}
          {list.present && (
            <div className="space-y-1 border-t border-border pt-3">
              <Button type="button" variant="outline" disabled={busy} onClick={() => setConfirm({ action: "archive" })}>
                {t("games.boxSnapshots.archive")}
              </Button>
              <p className="text-sm text-muted-foreground">
                {t("games.boxSnapshots.archiveDescription", { folder: sandboxie?.archiveFolder ?? "" })}
              </p>
            </div>
          )}
        </>
      )}
      <Dialog.Root
        open={renaming !== null}
        onOpenChange={(open) => {
          if (!open) setRenaming(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{t("games.boxSnapshots.renameTitle")}</Dialog.Title>
            <form
              className="space-y-4"
              onSubmit={(event) => {
                event.preventDefault();
                rename();
              }}
            >
              <div className="space-y-1">
                <label htmlFor={renameId} className="text-sm">
                  {t("games.boxSnapshots.label")}
                </label>
                <Input
                  id={renameId}
                  value={newLabel}
                  maxLength={MAX_LABEL_LENGTH}
                  autoFocus
                  onChange={(event) => setNewLabel(event.currentTarget.value)}
                />
                {renaming?.automatic && (
                  <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.renameAutomatic")}</p>
                )}
              </div>
              <div className="flex justify-end gap-2">
                <Dialog.Close render={<Button type="button" variant="outline" />}>{t("common.cancel")}</Dialog.Close>
                <Button type="submit" disabled={!newLabel.trim()}>
                  {t("games.boxSnapshots.renameSave")}
                </Button>
              </div>
            </form>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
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
                  {t(
                    `games.boxSnapshots.${confirm.action}ConfirmTitle`,
                    confirm.action === "archive" ? { box: boxName } : { label: confirm.snapshot.label },
                  )}
                </AlertDialog.Title>
                <AlertDialog.Description className="text-sm text-muted-foreground">
                  {t(`games.boxSnapshots.${confirm.action}ConfirmDescription`, { box: boxName })}
                </AlertDialog.Description>
                <div className="flex justify-end gap-2">
                  <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                    {t("common.cancel")}
                  </AlertDialog.Close>
                  <Button
                    type="button"
                    variant={confirm.action === "retrieve" ? "default" : "destructive"}
                    onClick={confirmAction}
                  >
                    {t(`games.boxSnapshots.${confirm.action}`)}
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
