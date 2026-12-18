import { useEffect, useId, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { BoxSnapshotProgress, boxSnapshotErrorKey } from "@/features/games/boxSnapshotProgress";
import {
  refreshSandboxieSettings,
  setSandboxieSettings,
  useSettingsSnapshot,
  type SandboxieSettings as Settings,
} from "@/settings";

/** A change of the snapshot folder that waits for the player to choose what becomes of the old one. */
type FolderChange = { from: string; to: string | null };

export function SandboxieSettings() {
  const { t } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const [loadError, setLoadError] = useState(false);
  const [enabled, setEnabled] = useState(sandboxie?.enabled ?? false);
  const [installDir, setInstallDir] = useState(sandboxie?.installDir ?? "");
  const [defaultBox, setDefaultBox] = useState(sandboxie?.defaultBox ?? "");
  const [keepVolume, setKeepVolume] = useState(sandboxie?.keepVolume ?? true);
  const [archiveFolder, setArchiveFolder] = useState(sandboxie?.archiveFolder ?? "");
  const [snapshotNewGames, setSnapshotNewGames] = useState(sandboxie?.snapshotNewGames ?? false);
  const [error, setError] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [folderChange, setFolderChange] = useState<FolderChange | null>(null);
  const [moving, setMoving] = useState(false);
  const [moved, setMoved] = useState<string | null>(null);
  const [moveError, setMoveError] = useState<string | null>(null);
  const enabledId = useId();
  const installId = useId();
  const boxId = useId();
  const keepVolumeId = useId();
  const archiveId = useId();
  const snapshotNewGamesId = useId();
  const saved = useRef<Settings | null>(sandboxie);
  const pending = useRef<Promise<boolean> | null>(null);

  useEffect(() => {
    if (!sandboxie) void refreshSandboxieSettings().then((ok) => setLoadError(!ok));
  }, [sandboxie]);
  useEffect(() => {
    if (sandboxie) {
      if (!saved.current) {
        setEnabled(sandboxie.enabled);
        setInstallDir(sandboxie.installDir ?? "");
        setDefaultBox(sandboxie.defaultBox);
        setKeepVolume(sandboxie.keepVolume);
        setArchiveFolder(sandboxie.archiveFolder ?? "");
        setSnapshotNewGames(sandboxie.snapshotNewGames ?? false);
      }
      saved.current = sandboxie;
    }
  }, [sandboxie]);

  function saveChange(change: Partial<Settings>) {
    const operation = (pending.current ?? Promise.resolve(true))
      .then(async (previousSucceeded) => {
        if (!previousSucceeded) return false;
        if (!saved.current) return false;
        const next = { ...saved.current, ...change };
        if (
          next.enabled === saved.current.enabled &&
          next.installDir === saved.current.installDir &&
          next.defaultBox === saved.current.defaultBox &&
          next.keepVolume === saved.current.keepVolume &&
          (next.archiveFolder ?? null) === (saved.current.archiveFolder ?? null) &&
          (next.snapshotNewGames ?? false) === (saved.current.snapshotNewGames ?? false)
        )
          return true;
        const ok = await setSandboxieSettings(next);
        if (ok) saved.current = next;
        setSaveError(!ok);
        return ok;
      })
      .catch((reason: unknown) => {
        console.error("Failed to queue Sandboxie settings:", reason);
        setSaveError(true);
        return false;
      });
    pending.current = operation;
    void operation.then(() => {
      if (pending.current === operation) pending.current = null;
    });
    return operation;
  }

  function changeEnabled(value: boolean) {
    if (value && !defaultBox.trim()) {
      setError(true);
      return;
    }
    setEnabled(value);
    void saveChange({ enabled: value }).then((ok) => {
      if (!ok) setEnabled((current) => (current === value ? (saved.current?.enabled ?? false) : current));
    });
  }

  function changeKeepVolume(value: boolean) {
    setKeepVolume(value);
    void saveChange({ keepVolume: value }).then((ok) => {
      if (!ok) setKeepVolume((current) => (current === value ? (saved.current?.keepVolume ?? true) : current));
    });
  }

  function changeSnapshotNewGames(value: boolean) {
    setSnapshotNewGames(value);
    void saveChange({ snapshotNewGames: value }).then((ok) => {
      if (!ok)
        setSnapshotNewGames((current) => (current === value ? (saved.current?.snapshotNewGames ?? false) : current));
    });
  }

  function saveInstallDir(value: string) {
    const trimmed = value.trim();
    void saveChange({ installDir: trimmed || null }).then((ok) => {
      if (ok) setInstallDir((current) => (current === value ? trimmed : current));
    });
  }

  function saveArchiveFolder(value: string) {
    const trimmed = value.trim();
    const from = saved.current?.archiveFolder ?? null;
    // The snapshots of the old folder may be moved, and an empty one turns snapshots off.
    if (from !== null && (trimmed || null) !== from) {
      setFolderChange({ from, to: trimmed || null });
      return;
    }
    setFolder(trimmed || null);
  }

  function setFolder(folder: string | null) {
    setMoved(null);
    setMoveError(null);
    void saveChange({ archiveFolder: folder }).then((ok) => {
      setArchiveFolder(ok ? (folder ?? "") : (saved.current?.archiveFolder ?? ""));
    });
  }

  function cancelFolderChange() {
    setFolderChange(null);
    setArchiveFolder(saved.current?.archiveFolder ?? "");
  }

  async function moveFolder(folder: string) {
    setFolderChange(null);
    setMoving(true);
    setMoved(null);
    setMoveError(null);
    try {
      const { oldKept } = await invoke<{ oldKept: boolean }>("move_snapshot_folder", { folder });
      if (saved.current) saved.current = { ...saved.current, archiveFolder: folder };
      setArchiveFolder(folder);
      setMoved(oldKept ? "settings.launch.sandboxie.movedKept" : "settings.launch.sandboxie.moved");
      await refreshSandboxieSettings();
    } catch (reason) {
      console.error("Failed to move the snapshot folder:", reason);
      setMoveError(boxSnapshotErrorKey(reason, "settings.launch.sandboxie.moveError"));
      setArchiveFolder(saved.current?.archiveFolder ?? "");
    } finally {
      setMoving(false);
    }
  }

  function saveDefaultBox(value: string) {
    const trimmed = value.trim();
    if (!trimmed) {
      setError(true);
      return;
    }
    setError(false);
    void saveChange({ defaultBox: trimmed }).then((ok) => {
      if (ok) setDefaultBox((current) => (current === value ? trimmed : current));
    });
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div>
          <label htmlFor={enabledId} className="text-base font-semibold">
            {t("settings.launch.sandboxie.title")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.description")}</p>
        </div>
        <Switch.Root
          id={enabledId}
          checked={enabled}
          disabled={!sandboxie}
          onCheckedChange={changeEnabled}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {loadError && !sandboxie && (
        <div role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.loadError")}{" "}
          <Button
            type="button"
            variant="outline"
            onClick={() => void refreshSandboxieSettings().then((ok) => setLoadError(!ok))}
          >
            {t("audio.retry")}
          </Button>
        </div>
      )}
      <div className="space-y-1">
        <label htmlFor={installId} className="text-sm">
          {t("settings.launch.sandboxie.installDir")}
        </label>
        <Input
          id={installId}
          value={installDir}
          disabled={!sandboxie}
          onChange={(event) => setInstallDir(event.currentTarget.value)}
          onBlur={(event) => saveInstallDir(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
        <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.installDirDescription")}</p>
      </div>
      <div className="space-y-1">
        <label htmlFor={boxId} className="text-sm">
          {t("settings.launch.sandboxie.defaultBox")}
        </label>
        <Input
          id={boxId}
          value={defaultBox}
          disabled={!sandboxie}
          aria-invalid={error}
          onChange={(event) => {
            setDefaultBox(event.currentTarget.value);
            setError(false);
          }}
          onBlur={(event) => saveDefaultBox(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
      </div>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={keepVolumeId} className="text-sm">
            {t("settings.launch.sandboxie.keepVolume")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.keepVolumeDescription")}</p>
        </div>
        <Switch.Root
          id={keepVolumeId}
          checked={keepVolume}
          disabled={!sandboxie}
          onCheckedChange={changeKeepVolume}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="space-y-1">
        <label htmlFor={archiveId} className="text-sm">
          {t("settings.launch.sandboxie.archiveFolder")}
        </label>
        <Input
          id={archiveId}
          value={archiveFolder}
          disabled={!sandboxie || moving}
          placeholder={"\\\\NAS\\Primula"}
          onChange={(event) => setArchiveFolder(event.currentTarget.value)}
          onBlur={(event) => saveArchiveFolder(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
        <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.archiveFolderDescription")}</p>
        {moving && <BoxSnapshotProgress boxName={null} message={t("settings.launch.sandboxie.moving")} />}
        {moved && <p className="text-sm text-muted-foreground">{t(moved)}</p>}
        {moveError && (
          <p role="alert" className="text-sm text-destructive">
            {t("settings.launch.sandboxie.moveError")}
            {moveError !== "settings.launch.sandboxie.moveError" && ` ${t(moveError)}`}
          </p>
        )}
      </div>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={snapshotNewGamesId} className="text-sm">
            {t("settings.launch.sandboxie.snapshotNewGames")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.snapshotNewGamesDescription")}</p>
        </div>
        <Switch.Root
          id={snapshotNewGamesId}
          checked={snapshotNewGames}
          disabled={!sandboxie}
          onCheckedChange={changeSnapshotNewGames}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.invalidBox")}
        </p>
      )}
      {saveError && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.saveError")}
        </p>
      )}
      <AlertDialog.Root
        open={folderChange !== null}
        onOpenChange={(open) => {
          if (!open) cancelFolderChange();
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            {folderChange && (
              <>
                <AlertDialog.Title className="text-lg font-semibold">
                  {t(
                    folderChange.to === null
                      ? "settings.launch.sandboxie.folderClearTitle"
                      : "settings.launch.sandboxie.folderChangeTitle",
                  )}
                </AlertDialog.Title>
                <AlertDialog.Description className="text-sm text-muted-foreground">
                  {t(
                    folderChange.to === null
                      ? "settings.launch.sandboxie.folderClearDescription"
                      : "settings.launch.sandboxie.folderChangeDescription",
                    { from: folderChange.from, to: folderChange.to },
                  )}
                </AlertDialog.Description>
                <div className="flex justify-end gap-2">
                  <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                    {t("common.cancel")}
                  </AlertDialog.Close>
                  {folderChange.to === null ? (
                    <Button
                      type="button"
                      variant="destructive"
                      onClick={() => {
                        setFolderChange(null);
                        setFolder(null);
                      }}
                    >
                      {t("settings.launch.sandboxie.clearFolder")}
                    </Button>
                  ) : (
                    <>
                      <Button
                        type="button"
                        variant="outline"
                        onClick={() => {
                          setFolderChange(null);
                          setFolder(folderChange.to);
                        }}
                      >
                        {t("settings.launch.sandboxie.keepSnapshots")}
                      </Button>
                      <Button type="button" onClick={() => void moveFolder(folderChange.to!)}>
                        {t("settings.launch.sandboxie.moveSnapshots")}
                      </Button>
                    </>
                  )}
                </div>
              </>
            )}
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
