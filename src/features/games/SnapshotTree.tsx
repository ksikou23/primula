import type { ReactNode } from "react";
import { Lock } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { formatSize, type BoxSnapshot } from "./boxSnapshotProgress";
import { layoutSnapshotGraph, type GraphRow } from "./snapshotGraph";

const LANE_WIDTH = 14;
const ROW_HEIGHT = 56;
const DOT_RADIUS = 4;
/** The label the backend gives the state a box had before it was switched to another version. */
const LABEL_BEFORE_SWITCH = "Auto-save before switching";

/** The snapshots of a box, newest first, with lines from each to the one it was taken after. */
export function SnapshotTree<T extends BoxSnapshot>({
  snapshots,
  current,
  changed = null,
  tags,
  actions,
  onSelect,
}: {
  snapshots: T[];
  current: string | null;
  /** Whether the box has changed since the current one, or null if that is not known. */
  changed?: boolean | null;
  /** Words added to what is told of a snapshot, such as where it is kept. */
  tags?: (snapshot: T) => (string | null)[];
  actions: (snapshot: T) => ReactNode;
  /** Chooses the snapshot of a row that is clicked, which its actions offer to the keyboard. */
  onSelect?: (snapshot: T) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });
  const rows = layoutSnapshotGraph(snapshots.map(({ id, parent }) => ({ id, parent: parent ?? null })));
  const lanes = Math.max(1, ...rows.map((row) => Math.max(row.above.length, row.below.length, row.column + 1)));

  // The rows share the columns of the list, so that the date, size and PC of each line up whatever
  // the length of the others.
  return (
    <ul className="grid grid-cols-[auto_auto_auto_minmax(0,1fr)_auto] gap-x-2 rounded-md border border-border">
      {snapshots.map((snapshot, index) => {
        const isCurrent = snapshot.id === current;
        const rest = [snapshot.computer, ...(tags?.(snapshot) ?? [])].filter(Boolean);
        return (
          <li
            key={snapshot.id}
            data-current={isCurrent || undefined}
            className={`col-span-full grid grid-cols-subgrid grid-rows-2 pr-2 ${onSelect ? "cursor-pointer hover:bg-muted" : ""}`}
            style={{ height: ROW_HEIGHT }}
            onClick={onSelect && (() => onSelect(snapshot))}
          >
            <div className="row-span-2">
              <GraphCell row={rows[index]} id={snapshot.id} lanes={lanes} filled={isCurrent} />
            </div>
            <div className="col-span-3 min-w-0 self-end">
              <p className="flex items-center gap-2 text-sm font-medium">
                <span className="truncate">{snapshotLabel(snapshot, t)}</span>
                {snapshot.locked && (
                  <Lock
                    className="size-3.5 shrink-0 text-muted-foreground"
                    role="img"
                    aria-label={t("games.boxSnapshots.lockedMark")}
                  />
                )}
                {isCurrent && (
                  <>
                    <span className="shrink-0 rounded bg-primary px-1.5 text-xs text-primary-foreground">
                      {t("games.boxSnapshots.current")}
                    </span>
                    {changed !== null && (
                      <span
                        className={`shrink-0 rounded border px-1.5 text-xs ${
                          changed
                            ? "border-amber-500 text-amber-700 dark:text-amber-400"
                            : "border-border font-normal text-muted-foreground"
                        }`}
                        title={t(changed ? "games.boxSnapshots.changedHint" : "games.boxSnapshots.unchangedHint")}
                      >
                        {t(changed ? "games.boxSnapshots.changed" : "games.boxSnapshots.unchanged")}
                      </span>
                    )}
                  </>
                )}
              </p>
            </div>
            <div className="row-span-2 flex items-center gap-2">{actions(snapshot)}</div>
            <p className="self-start text-xs whitespace-nowrap text-muted-foreground tabular-nums">
              {dateFormat.format(new Date(snapshot.createdAt))}
            </p>
            <p className="self-start pl-2 text-xs whitespace-nowrap text-muted-foreground tabular-nums">
              {snapshot.addedSize == null
                ? formatSize(snapshot.size, locale)
                : t("games.boxSnapshots.addedSize", {
                    added: formatSize(snapshot.addedSize, locale),
                    total: formatSize(snapshot.size, locale),
                  })}
            </p>
            <p className="flex min-w-0 gap-4 self-start pl-2 text-xs text-muted-foreground">
              {rest.map((word, wordIndex) => (
                <span key={wordIndex} className="truncate">
                  {word}
                </span>
              ))}
            </p>
          </li>
        );
      })}
    </ul>
  );
}

/** The name of a snapshot; one saved by itself is named for how it was saved, in the app's language. */
export function snapshotLabel(snapshot: BoxSnapshot, t: TFunction) {
  if (!snapshot.automatic) return snapshot.label;
  if (!snapshot.parent) return t("games.boxSnapshots.firstVersion");
  return t(
    snapshot.label === LABEL_BEFORE_SWITCH
      ? "games.boxSnapshots.automaticBeforeSwitch"
      : "games.boxSnapshots.automatic",
  );
}

function GraphCell({ row, id, lanes, filled }: { row: GraphRow; id: string; lanes: number; filled: boolean }) {
  const x = (lane: number) => LANE_WIDTH * lane + LANE_WIDTH / 2 + 4;
  const middle = ROW_HEIGHT / 2;
  return (
    <svg
      aria-hidden
      width={LANE_WIDTH * lanes + 8}
      height={ROW_HEIGHT}
      className="shrink-0 stroke-muted-foreground"
      strokeWidth={1.5}
      fill="none"
    >
      {row.above.map((lane, index) =>
        lane === null ? null : lane === id ? (
          <line key={`a${index}`} x1={x(index)} y1={0} x2={x(row.column)} y2={middle} />
        ) : (
          <line key={`a${index}`} x1={x(index)} y1={0} x2={x(index)} y2={ROW_HEIGHT} />
        ),
      )}
      {row.below[row.column] != null && <line x1={x(row.column)} y1={middle} x2={x(row.column)} y2={ROW_HEIGHT} />}
      <circle
        cx={x(row.column)}
        cy={middle}
        r={DOT_RADIUS}
        className={filled ? "fill-primary stroke-primary" : "fill-background"}
      />
    </svg>
  );
}
