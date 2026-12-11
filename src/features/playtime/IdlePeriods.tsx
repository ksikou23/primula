import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Dialog } from "@base-ui/react/dialog";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { watchBackendChanges } from "@/lib/backendChanges";
import { useSettingsSnapshot } from "@/settings";
import { useGameTitle } from "../games/useGameTitle";
import {
  formatClock,
  formatPlaytime,
  idlePeriodCut,
  idlePeriodSeconds,
  type IdlePeriod,
  type PlaytimeSettings,
} from "./playtime";

const IDLE_PERIODS_CHANGED_EVENT = "idle-periods-changed";
/** Keep options offered in the dialog besides keeping nothing or everything. */
const KEEP_FIRST_MINUTES = [5, 15, 30] as const;

/** Reads the periods without input of a date, or the unreviewed ones, again whenever they change. */
function useIdlePeriods(date: string | null, gameId: string | undefined, revision = 0) {
  const [periods, setPeriods] = useState<IdlePeriod[]>([]);
  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const next = await invoke<IdlePeriod[]>("get_idle_periods", { date, gameId: gameId ?? null });
        if (!cancelled) setPeriods(next);
        return true;
      } catch (error) {
        if (cancelled) return true;
        console.error("Failed to retrieve idle periods:", error);
        return error === "unsupported_platform";
      }
    }
    const stop = watchBackendChanges(IDLE_PERIODS_CHANGED_EVENT, load, { reloadOnFocus: true });
    return () => {
      cancelled = true;
      stop();
    };
  }, [date, gameId, revision]);
  return periods;
}

function usePlaytimeSettings(): PlaytimeSettings | undefined {
  // The snapshot is missing when the app could not start.
  return (useSettingsSnapshot() as { playtime?: PlaytimeSettings } | undefined)?.playtime;
}

function formatDuration(seconds: number, settings: PlaytimeSettings | undefined, t: TFunction): string {
  return settings
    ? formatPlaytime(seconds, settings, t)
    : t("playtime.minutes", { minutes: Math.floor((seconds + 30) / 60) });
}

function usePeriodText(period: IdlePeriod) {
  const { t, i18n } = useTranslation();
  const settings = usePlaytimeSettings();
  const gameTitle = useGameTitle();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  return {
    title: gameTitle(period.gameId, period.title) ?? t("games.unknownTitle"),
    lastInput: formatClock(period.lastInputAt, locale),
    start: formatClock(period.startedAt, locale),
    end: formatClock(period.endedAt, locale),
    time: formatDuration(idlePeriodSeconds(period), settings, t),
    duration: (seconds: number) => formatDuration(seconds, settings, t),
    clock: (value: Date) => formatClock(value, locale),
  };
}

function awaitingReview(period: IdlePeriod) {
  return period.status === "unreviewed" && period.reviewRequired;
}

async function keepMinutes(period: IdlePeriod, keptMinutes: number) {
  await invoke("set_idle_period_kept", { periodId: period.periodId, keptMinutes });
}

/** A slider choosing until when the user was playing, with what that keeps and leaves out. */
function KeptRangeSlider({
  period,
  id,
  kept,
  disabled,
  onChange,
}: {
  period: IdlePeriod;
  id: string;
  kept: number;
  disabled: boolean;
  onChange: (kept: number) => void;
}) {
  const { t } = useTranslation();
  const text = usePeriodText(period);
  return (
    <div className="space-y-2">
      <label htmlFor={id} className="text-sm">
        {kept === 0
          ? t("playtime.idlePeriod.playedUntilStart", { time: text.start })
          : t("playtime.idlePeriod.playedUntil", { time: text.clock(idlePeriodCut(period, kept)) })}
      </label>
      <input
        id={id}
        type="range"
        min={0}
        max={period.slotMilliseconds.length}
        step={1}
        value={kept}
        disabled={disabled}
        className="w-full accent-primary disabled:opacity-50"
        onChange={(event) => onChange(Number(event.currentTarget.value))}
      />
      <div className="flex justify-between text-xs text-muted-foreground tabular-nums">
        <span>{text.start}</span>
        <span>{text.end}</span>
      </div>
      <p className="text-sm tabular-nums">
        {t("playtime.idlePeriod.summary", {
          kept: text.duration(idlePeriodSeconds(period, 0, kept)),
          excluded: text.duration(idlePeriodSeconds(period, kept)),
        })}
      </p>
    </div>
  );
}

/** Lets the user choose how much of a period without input to keep in playtime. */
export function IdlePeriodDialog({
  period,
  open,
  onOpenChange,
}: {
  period: IdlePeriod;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const text = usePeriodText(period);
  const slots = period.slotMilliseconds.length;
  // A period awaiting review starts from the suggested range, and a reviewed one from what is kept.
  const initial = Math.min(awaitingReview(period) ? period.suggestedMinutes : period.keptMinutes, slots);
  const [kept, setKept] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);

  useEffect(() => {
    if (open) {
      setKept(initial);
      setError(false);
    }
  }, [open, initial]);

  async function save(value: number) {
    setSaving(true);
    try {
      await keepMinutes(period, value);
      onOpenChange(false);
    } catch (error) {
      console.error("Failed to change idle period:", error);
      setError(true);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog.Root open={open} onOpenChange={(next) => !saving && onOpenChange(next)}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("playtime.idlePeriod.dialogTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">
            {t("playtime.idlePeriod.dialogDescription", text)}
          </Dialog.Description>
          <div className="flex flex-wrap gap-2">
            <Button type="button" variant="outline" size="sm" disabled={saving} onClick={() => setKept(0)}>
              {t("playtime.idlePeriod.excludeAll")}
            </Button>
            {KEEP_FIRST_MINUTES.filter((minutes) => minutes < slots).map((minutes) => (
              <Button
                key={minutes}
                type="button"
                variant="outline"
                size="sm"
                disabled={saving}
                onClick={() => setKept(minutes)}
              >
                {t("playtime.idlePeriod.keepFirst", { minutes })}
              </Button>
            ))}
            <Button type="button" variant="outline" size="sm" disabled={saving} onClick={() => setKept(slots)}>
              {t("playtime.idlePeriod.keepAll")}
            </Button>
          </div>
          <KeptRangeSlider
            period={period}
            id={`idle-period-${period.periodId}`}
            kept={kept}
            disabled={saving}
            onChange={setKept}
          />
          {error && (
            <p role="alert" className="text-sm text-destructive">
              {t("playtime.idlePeriod.saveError")}
            </p>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            <Button type="button" variant="outline" disabled={saving} onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
            <Button type="button" disabled={saving} onClick={() => void save(kept)}>
              {t("playtime.idlePeriod.save")}
            </Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Describes what keeping the first `kept` minutes of the period keeps and leaves out. */
function useKeptStatus(period: IdlePeriod, kept: number) {
  const { t } = useTranslation();
  const text = usePeriodText(period);
  const slots = period.slotMilliseconds.length;
  return kept === 0
    ? t("playtime.idlePeriod.statusExcluded")
    : kept >= slots
      ? t("playtime.idlePeriod.statusKept")
      : t("playtime.idlePeriod.statusPartly", {
          kept: text.duration(idlePeriodSeconds(period, 0, kept)),
          excluded: text.duration(idlePeriodSeconds(period, kept)),
        });
}

/** Asks until when the user was playing in a period without input that requires a review. */
function IdlePeriodNotice({ period }: { period: IdlePeriod }) {
  const { t } = useTranslation();
  const text = usePeriodText(period);
  const slots = period.slotMilliseconds.length;
  const current = useKeptStatus(period, Math.min(period.keptMinutes, slots));
  const [kept, setKept] = useState(() => Math.min(period.suggestedMinutes, slots));
  const chosen = useKeptStatus(period, kept);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  const id = `idle-period-notice-${period.periodId}`;

  async function save() {
    setSaving(true);
    try {
      await keepMinutes(period, kept);
      setError(false);
    } catch (error) {
      console.error("Failed to change idle period:", error);
      setError(true);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div role="status" className="space-y-1.5 rounded-lg border border-border bg-card px-3 py-2 text-sm">
      <div className="flex min-w-0 items-baseline justify-between gap-3">
        <p className="truncate font-medium" title={text.title}>
          {text.title}
        </p>
        <p className="shrink-0 text-xs text-muted-foreground">
          {t("playtime.idlePeriod.noticeCurrent", { status: current })}
        </p>
      </div>
      <label htmlFor={id} className="block">
        {t("playtime.idlePeriod.noticeReview", { time: text.time })}
      </label>
      <div className="flex items-center gap-2 text-xs text-muted-foreground tabular-nums">
        <span>{text.start}</span>
        <input
          id={id}
          type="range"
          min={0}
          max={slots}
          step={1}
          value={kept}
          disabled={saving}
          aria-valuetext={chosen}
          className="min-w-0 flex-1 accent-primary disabled:opacity-50"
          onChange={(event) => setKept(Number(event.currentTarget.value))}
        />
        <span>{text.end}</span>
        <Button type="button" size="sm" className="ml-1" disabled={saving} onClick={() => void save()}>
          {t("playtime.idlePeriod.confirm")}
        </Button>
      </div>
      <p className="text-xs text-muted-foreground tabular-nums">
        {t("playtime.idlePeriod.noticeChoice", {
          until:
            kept === 0
              ? t("playtime.idlePeriod.playedUntilStart", { time: text.start })
              : t("playtime.idlePeriod.playedUntil", { time: text.clock(idlePeriodCut(period, kept)) }),
          kept: text.duration(idlePeriodSeconds(period, 0, kept)),
          excluded: text.duration(idlePeriodSeconds(period, kept)),
        })}
      </p>
      {error && (
        <p role="alert" className="text-destructive">
          {t("playtime.idlePeriod.saveError")}
        </p>
      )}
    </div>
  );
}
/** Notices for periods without input that wait for the user to choose what to keep. */
export function IdlePeriodNotices() {
  const periods = useIdlePeriods(null, undefined);
  if (periods.length === 0) return null;
  return (
    <div className="space-y-2 pt-4">
      {periods.map((period) => (
        <IdlePeriodNotice key={period.periodId} period={period} />
      ))}
    </div>
  );
}

function IdlePeriodItem({ period, showTitle }: { period: IdlePeriod; showTitle: boolean }) {
  const { t } = useTranslation();
  const text = usePeriodText(period);
  const [dialogOpen, setDialogOpen] = useState(false);
  const slots = period.slotMilliseconds.length;
  const kept = Math.min(period.keptMinutes, slots);
  const keptStatus = useKeptStatus(period, kept);

  const status =
    period.status === "open"
      ? t("playtime.idlePeriod.statusOpen")
      : awaitingReview(period)
        ? t("playtime.idlePeriod.statusPending", { status: keptStatus })
        : keptStatus;
  return (
    <li className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border p-2 text-sm">
      <div className="min-w-0">
        <p className="tabular-nums">
          {showTitle && <span className="mr-2 font-medium">{text.title}</span>}
          {t("playtime.idlePeriod.range", text)}
        </p>
        <p className="text-muted-foreground">{status}</p>
      </div>
      {period.status !== "open" && (
        <Button type="button" variant="outline" size="sm" onClick={() => setDialogOpen(true)}>
          {t("playtime.idlePeriod.change")}
        </Button>
      )}
      <IdlePeriodDialog period={period} open={dialogOpen} onOpenChange={setDialogOpen} />
    </li>
  );
}

/** Lists the periods without input on a date in the playtime history. */
export function IdlePeriodList({ date, gameId, revision }: { date: string; gameId?: string; revision: number }) {
  const { t } = useTranslation();
  const periods = useIdlePeriods(date, gameId, revision);
  if (periods.length === 0) return null;
  return (
    <section className="space-y-2">
      <h3 className="text-sm font-semibold">{t("playtime.idlePeriod.listTitle")}</h3>
      <p className="text-sm text-muted-foreground">{t("playtime.idlePeriod.listDescription")}</p>
      <ul className="space-y-2">
        {periods.map((period) => (
          <IdlePeriodItem key={period.periodId} period={period} showTitle={gameId === undefined} />
        ))}
      </ul>
    </section>
  );
}
