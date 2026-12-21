import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

type Progress = { boxName: string; done: number; total: number };

export type BoxSnapshot = {
  id: string;
  label: string;
  createdAt: string;
  size: number;
  /** The bytes it added to the store after its parent, or null if the parent is not known. */
  addedSize?: number | null;
  /** The snapshot the box was at when this one was taken. */
  parent?: string | null;
  /** The PC it was taken on. */
  computer?: string | null;
  /** Whether it was saved by itself when the games in the box ended. */
  automatic?: boolean;
  /** Whether it is kept from deletion until unlocked. */
  locked?: boolean;
};
export type ArchivedSnapshot = BoxSnapshot & { boxName: string; games: { gameId: string; title: string }[] };

/** What retrieving a snapshot from the archive left undone: the games it could not link. */
export type RetrievedSnapshot = { unlinkedGameIds: string[] };

const KNOWN_ERRORS = [
  "not_sandboxed",
  "box_snapshot_busy",
  "box_in_use",
  "box_exists",
  "box_not_found",
  "box_not_removed",
  "sandboxie_error",
  "disk_full",
  "invalid_label",
  "snapshot_not_found",
  "snapshot_locked",
  "archive_folder_not_set",
  "archive_unavailable",
  "games_not_restored",
  "default_box",
  "invalid_box_name",
  "box_name_used",
  "box_folder_exists",
];

/** The message for a failed box snapshot operation. */
export function boxSnapshotErrorKey(reason: unknown, fallback: string) {
  return typeof reason === "string" && KNOWN_ERRORS.includes(reason) ? `games.boxSnapshots.errors.${reason}` : fallback;
}

export function formatSize(bytes: number, locale: string) {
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

/** Shows what an operation on a box is doing and how far it has got. */
export function BoxSnapshotProgress({ boxName, message }: { boxName: string | null; message: string }) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const [progress, setProgress] = useState<Progress | null>(null);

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

  const percent =
    progress && (boxName === null || progress.boxName === boxName) && progress.total > 0
      ? Math.floor((progress.done / progress.total) * 100)
      : null;
  return (
    <div className="space-y-1" role="status">
      <p className="text-sm">
        {message}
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
  );
}
