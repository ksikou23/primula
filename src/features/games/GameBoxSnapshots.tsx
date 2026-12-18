import { useEffect, useId, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useGameData } from "@/gameData";

type BoxSnapshot = { id: string; label: string; createdAt: string; size: number };
type BoxSnapshotList = { boxName: string; gameIds: string[]; snapshots: BoxSnapshot[] };
type Progress = { boxName: string; done: number; total: number };
type Confirm = { action: "restore" | "delete"; snapshot: BoxSnapshot };

const MAX_LABEL_LENGTH = 100;
const KNOWN_ERRORS = [
  "not_sandboxed",
  "box_snapshot_busy",
  "box_in_use",
  "sandboxie_error",
  "disk_full",
  "invalid_label",
  "snapshot_not_found",
];

function errorKey(reason: unknown, fallback: string) {
  return typeof reason === "string" && KNOWN_ERRORS.includes(reason) ? `games.boxSnapshots.errors.${reason}` : fallback;
}

function formatSize(bytes: number, locale: string) {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return new Intl.NumberFormat(locale, {
    style: "unit",
    unit: units[unit],
    unitDisplay: "short",
    maximumFractionDigits: unit < 2 ? 0 : 1,
  }).format(value);
}

/** Snapshots of the Sandboxie box a game is launched in, to bring the box back to an earlier state. */
export function GameBoxSnapshots({ gameId, onClose }: { gameId: string; onClose: () => void }) {
  const { t, i18n } = useTranslation();
  const { data } = useGameData();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const [list, setList] = useState<BoxSnapshotList | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [running, setRunning] = useState<"create" | "restore" | "delete" | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const labelId = useId();
  const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });

  async function load() {
    try {
      setList(await invoke<BoxSnapshotList>("list_box_snapshots", { gameId }));
      setLoadError(null);
    } catch (reason) {
      console.error("Failed to load box snapshots:", reason);
      setLoadError(errorKey(reason, "games.boxSnapshots.loadError"));
    }
  }

  useEffect(() => {
    void load();
  }, [gameId]);

  useEffect(() => {
    let active = true;
    const unlisten = listen<Progress>("box-snapshot-progress", (event) => {
      if (active) setProgress(event.payload);
    });
    return () => {
      active = false;
      void unlisten.then((stop) => stop());
    };
  }, []);

  async function run(action: "create" | "restore" | "delete", task: () => Promise<unknown>, success: string) {
    if (running) return;
    setRunning(action);
    setProgress(null);
    setError(null);
    setDone(null);
    try {
      await task();
      setDone(success);
    } catch (reason) {
      console.error(`Failed to ${action} a box snapshot:`, reason);
      setError(errorKey(reason, `games.boxSnapshots.${action}Error`));
    } finally {
      setRunning(null);
      setProgress(null);
      await load();
    }
  }

  function create() {
    const trimmed = label.trim();
    if (!trimmed) {
      setError("games.boxSnapshots.errors.invalid_label");
      return;
    }
    void run(
      "create",
      async () => {
        await invoke("create_box_snapshot", { gameId, label: trimmed });
        setLabel("");
      },
      "games.boxSnapshots.created",
    );
  }

  function confirmAction() {
    if (!confirm) return;
    const { action, snapshot } = confirm;
    setConfirm(null);
    void run(
      action,
      () => invoke(`${action}_box_snapshot`, { gameId, snapshotId: snapshot.id }),
      `games.boxSnapshots.${action === "restore" ? "restored" : "deleted"}`,
    );
  }

  const otherGames = (list?.gameIds ?? [])
    .filter((id) => id !== gameId)
    .map((id) => data?.gamesById.get(id)?.title ?? id);
  const percent =
    progress && list && progress.boxName === list.boxName && progress.total > 0
      ? Math.floor((progress.done / progress.total) * 100)
      : null;

  return (
    <>
      <Dialog.Root
        open
        onOpenChange={(open) => {
          if (!open && !running) onClose();
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{t("games.boxSnapshots.title")}</Dialog.Title>
            {loadError && (
              <p role="alert" className="text-sm text-destructive">
                {t(loadError)}
              </p>
            )}
            {list && (
              <>
                <p className="text-sm text-muted-foreground">
                  {t("games.boxSnapshots.description", { box: list.boxName })}
                </p>
                {otherGames.length > 0 && (
                  <p className="text-sm text-muted-foreground">
                    {t("games.boxSnapshots.sharedBox", { games: otherGames.join(t("games.boxSnapshots.separator")) })}
                  </p>
                )}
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
                      disabled={running !== null}
                      onChange={(event) => setLabel(event.currentTarget.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          create();
                        }
                      }}
                    />
                    <Button type="button" disabled={running !== null} onClick={create}>
                      {t("games.boxSnapshots.create")}
                    </Button>
                  </div>
                  <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.createDescription")}</p>
                </div>
                {running && (
                  <div className="space-y-1" role="status">
                    <p className="text-sm">
                      {t(`games.boxSnapshots.running.${running}`)}
                      {percent !== null &&
                        progress &&
                        ` ${t("games.boxSnapshots.progress", {
                          percent,
                          done: formatSize(progress.done, locale),
                          total: formatSize(progress.total, locale),
                        })}`}
                    </p>
                    <div className="h-1.5 overflow-hidden rounded-full bg-muted">
                      <div className="h-full bg-primary transition-[width]" style={{ width: `${percent ?? 0}%` }} />
                    </div>
                  </div>
                )}
                {error && (
                  <p role="alert" className="text-sm text-destructive">
                    {t(error)}
                  </p>
                )}
                {done && !error && <p className="text-sm text-muted-foreground">{t(done)}</p>}
                {list.snapshots.length === 0 ? (
                  <p className="text-sm text-muted-foreground">{t("games.boxSnapshots.empty")}</p>
                ) : (
                  <ul className="divide-y divide-border rounded-md border border-border">
                    {list.snapshots.map((snapshot) => (
                      <li key={snapshot.id} className="flex items-center gap-2 p-2">
                        <div className="min-w-0 flex-1">
                          <p className="truncate text-sm font-medium">{snapshot.label}</p>
                          <p className="text-xs text-muted-foreground">
                            {dateFormat.format(new Date(snapshot.createdAt))} · {formatSize(snapshot.size, locale)}
                          </p>
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={running !== null}
                          onClick={() => setConfirm({ action: "restore", snapshot })}
                        >
                          {t("games.boxSnapshots.restore")}
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={running !== null}
                          onClick={() => setConfirm({ action: "delete", snapshot })}
                        >
                          {t("games.boxSnapshots.delete")}
                        </Button>
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )}
            <div className="flex justify-end">
              <Button type="button" variant="outline" disabled={running !== null} onClick={onClose}>
                {t("common.close")}
              </Button>
            </div>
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
                  {t(`games.boxSnapshots.${confirm.action}ConfirmTitle`, { label: confirm.snapshot.label })}
                </AlertDialog.Title>
                <AlertDialog.Description className="text-sm text-muted-foreground">
                  {t(`games.boxSnapshots.${confirm.action}ConfirmDescription`, { box: list?.boxName ?? "" })}
                </AlertDialog.Description>
                <div className="flex justify-end gap-2">
                  <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                    {t("common.cancel")}
                  </AlertDialog.Close>
                  <Button type="button" variant="destructive" onClick={confirmAction}>
                    {t(`games.boxSnapshots.${confirm.action}`)}
                  </Button>
                </div>
              </>
            )}
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
