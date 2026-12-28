import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { DayTimeline } from "./DayTimeline";
import { IdlePeriodList } from "./IdlePeriods";
import { PlaytimeBars } from "./PlaytimeBars";
import { PlaytimeHistoryDateSelector } from "./PlaytimeHistoryDateSelector";
import { availableHistoryDates, daysAround, formatDay, localToday, parseLocalDate } from "./activity";
import { formatPlaytime, type PlaytimeSettings } from "./playtime";
import { historyNeedsUpdate, type PlaytimeSaved } from "./usePlaytimeSaved";
import { useGameTitlesChanged } from "../games/useGameTitlesChanged";

export type DailyActivity = {
  gameId: string;
  title: string | null;
  playtimeSeconds: number;
  activityMinutes: number[];
};

export type History = {
  date: string;
  activities: DailyActivity[];
};

/** A date with records and the playtime on it. */
export type PlaytimeDay = { date: string; playtimeSeconds: number };

const CHART_DAYS = 30;

type State =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "loaded"; history: History; settings: PlaytimeSettings };

type DaysState =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "loaded"; days: PlaytimeDay[]; today: string; gameId: string | undefined; revision: number };

export function PlaytimeHistory({
  gameId,
  saved,
  initialHistory,
  initialSettings,
  initialSavedRevision,
  initialDate,
  onOpenGame,
}: {
  gameId?: string;
  saved: PlaytimeSaved;
  initialHistory?: History;
  initialSettings?: PlaytimeSettings;
  initialSavedRevision?: number;
  /** The day to show first instead of the one of `initialHistory`. */
  initialDate?: string;
  /** Opens a game of the shown day; left out on the page of a single game. */
  onOpenGame?: (gameId: string, date: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [date, setDate] = useState<string | null>(() => initialDate ?? initialHistory?.date ?? null);
  const [today, setToday] = useState(localToday);
  const [daysState, setDaysState] = useState<DaysState>({ status: "loading" });
  const [daysRetry, setDaysRetry] = useState(0);
  const [request, setRequest] = useState<{ date: string | null; version: number; dateChange: boolean }>({
    date: null,
    version: 0,
    dateChange: initialDate !== undefined,
  });
  const [seeded] = useState(() =>
    Boolean(initialHistory && initialSettings && (initialDate ?? initialHistory.date) === initialHistory.date),
  );
  const [state, setState] = useState<State>(() =>
    seeded && initialHistory && initialSettings
      ? { status: "loaded", history: initialHistory, settings: initialSettings }
      : { status: "loading" },
  );
  const [initialGameId] = useState(gameId);
  const selectedDateRef = useRef(date);
  const lastRevision = useRef(initialSavedRevision ?? 0);
  const previousToday = useRef(today);
  const rolloverFrom = useRef<string | null>(null);

  useEffect(() => {
    selectedDateRef.current = date;
  }, [date]);

  useEffect(() => {
    if (seeded && initialHistory?.date === selectedDateRef.current && initialSettings) {
      setState({ status: "loaded", history: initialHistory, settings: initialSettings });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only for new initial data
  }, [initialHistory]);

  useEffect(() => {
    let midnightTimer: number;
    const updateToday = () => {
      setToday(localToday());
      window.clearTimeout(midnightTimer);
      const now = new Date();
      const midnight = new Date(now);
      midnight.setHours(24, 0, 0, 0);
      midnightTimer = window.setTimeout(updateToday, midnight.getTime() - now.getTime());
    };
    updateToday();
    const timer = window.setInterval(updateToday, 60_000);
    window.addEventListener("focus", updateToday);
    document.addEventListener("visibilitychange", updateToday);
    return () => {
      window.clearInterval(timer);
      window.clearTimeout(midnightTimer);
      window.removeEventListener("focus", updateToday);
      document.removeEventListener("visibilitychange", updateToday);
    };
  }, []);

  useEffect(() => {
    if (!saved.initialized) return;
    let cancelled = false;
    invoke<PlaytimeDay[]>("get_playtime_days", { gameId: gameId ?? null })
      .then((days) => {
        if (!cancelled) {
          setDaysState({
            status: "loaded",
            days,
            today,
            gameId,
            revision: saved.revision,
          });
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load playtime by day:", error);
          setDaysState({ status: "error", error });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [gameId, today, saved.initialized, saved.revision, daysRetry]);

  useEffect(() => {
    if (daysState.status !== "error" || daysState.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => setDaysRetry((value) => value + 1), 10_000);
    return () => window.clearTimeout(timer);
  }, [daysState]);

  useEffect(() => {
    if (!saved.initialized || !titleChanges.initialized) return;
    if (seeded && gameId === initialGameId && request.version === 0 && titleChanges.revision === 0) return;
    let cancelled = false;
    const requestedDate = request.date ?? selectedDateRef.current;
    setState((current) => (current.status === "error" ? { status: "loading" } : current));
    Promise.all([
      invoke<History>("get_playtime_history", { gameId: gameId ?? null, date: requestedDate }),
      initialSettings ? Promise.resolve(initialSettings) : invoke<PlaytimeSettings>("get_playtime_settings"),
    ])
      .then(([history, settings]) => {
        if (!cancelled) {
          setState({ status: "loaded", history, settings });
          if (requestedDate === null) setDate(history.date);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load playtime history:", error);
          setState({ status: "error", error });
        }
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the initial values are fixed when the view opens
  }, [gameId, request, saved.initialized, titleChanges.initialized, titleChanges.revision]);

  useEffect(() => {
    if (lastRevision.current === saved.revision) return;
    const needsUpdate = historyNeedsUpdate(saved, lastRevision.current, date);
    lastRevision.current = saved.revision;
    if (needsUpdate) {
      setRequest((current) => ({
        date,
        version: current.version + 1,
        dateChange: current.dateChange && current.date === date,
      }));
    }
  }, [date, saved]);

  useEffect(() => {
    if (state.status !== "error" || state.error === "not_found" || state.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => {
      setRequest((current) => ({ date, version: current.version + 1, dateChange: false }));
    }, 10_000);
    return () => window.clearTimeout(timer);
  }, [date, state]);

  useEffect(() => {
    if (previousToday.current !== today) {
      rolloverFrom.current = rolloverFrom.current ?? previousToday.current;
      previousToday.current = today;
    }
    if (
      rolloverFrom.current === null ||
      date === null ||
      daysState.status !== "loaded" ||
      daysState.today !== today ||
      daysState.gameId !== gameId ||
      daysState.revision !== saved.revision
    )
      return;
    if (date === rolloverFrom.current && !daysState.days.some((day) => day.date === date)) {
      setDate(today);
      setRequest((current) => ({ date: today, version: current.version + 1, dateChange: false }));
    }
    rolloverFrom.current = null;
  }, [date, daysState, gameId, saved.revision, today]);

  const selectedDate = date ?? (state.status === "loaded" ? state.history.date : today);
  const current = state.status === "loaded" && state.history.date === selectedDate ? state : null;
  const days =
    daysState.status === "loaded" && daysState.today === today && daysState.gameId === gameId ? daysState.days : null;
  const dates = useMemo(
    () =>
      days
        ? availableHistoryDates(
            days.map((day) => day.date),
            today,
          )
        : [],
    [days, today],
  );
  const settings = initialSettings ?? (state.status === "loaded" ? state.settings : null);
  const activities = current && current.history.activities.length > 0 ? current.history.activities : null;
  const delayLoading = request.dateChange && !current && state.status !== "error";
  const showDelayedLoading = useDelayedNotice(delayLoading, request.version, 1000);

  function selectDate(value: string) {
    if (!dates.includes(value) || value > localToday()) return;
    setDate(value);
    if (value !== date) {
      setRequest((current) => ({ date: value, version: current.version + 1, dateChange: true }));
    }
  }

  return (
    <div className="space-y-4">
      {daysState.status === "error" && daysState.error !== "unsupported_platform" && (
        <p role="alert" className="text-sm text-destructive">
          {t("history.datesLoadError")}
        </p>
      )}
      {settings && (
        <PlaytimeChart
          days={days ?? []}
          dates={dates}
          today={today}
          selectedDate={selectedDate}
          settings={settings}
          locale={i18n.resolvedLanguage ?? i18n.language}
          onSelect={selectDate}
        />
      )}
      <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
        <div className="flex items-center gap-2">
          <PlaytimeHistoryDateSelector
            selectedDate={selectedDate}
            dates={dates}
            today={today}
            onSelectDate={selectDate}
          />
        </div>
        {activities && settings && (
          <p className="text-lg font-semibold tabular-nums">
            {t("history.dailyTotal", {
              time: formatPlaytime(
                activities.reduce((sum, activity) => sum + activity.playtimeSeconds, 0),
                settings,
                t,
              ),
            })}
          </p>
        )}
      </div>
      {activities && settings ? (
        <DayTimeline
          activities={activities}
          settings={settings}
          onOpenGame={onOpenGame && ((id) => onOpenGame(id, selectedDate))}
        />
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(
            state.error === "not_found"
              ? "history.gameNotFound"
              : state.error === "unsupported_platform"
                ? "history.unsupportedPlatform"
                : "history.loadError",
          )}
        </p>
      ) : !current && (!delayLoading || showDelayedLoading) ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("history.loading")}
        </p>
      ) : current ? (
        <p className="text-sm text-muted-foreground">{t("history.empty")}</p>
      ) : null}
      <IdlePeriodList date={selectedDate} gameId={gameId} revision={saved.revision} />
    </div>
  );
}

export function PlaytimeChart({
  days,
  dates,
  today,
  selectedDate,
  settings,
  locale,
  onSelect,
}: {
  days: PlaytimeDay[];
  dates: string[];
  today: string;
  selectedDate: string;
  settings: PlaytimeSettings;
  locale: string;
  onSelect: (date: string) => void;
}) {
  const { t } = useTranslation();
  const bars = useMemo(() => {
    const seconds = new Map(days.map((day) => [day.date, day.playtimeSeconds]));
    const short = new Intl.DateTimeFormat(locale, { month: "numeric", day: "numeric" });
    return daysAround(selectedDate, today, CHART_DAYS).map((date, index) => ({
      date,
      seconds: seconds.get(date) ?? 0,
      name: formatDay(date, locale),
      label: (CHART_DAYS - 1 - index) % 7 === 0 ? short.format(parseLocalDate(date)) : null,
      selectable: dates.includes(date),
    }));
  }, [dates, days, locale, selectedDate, today]);
  const last = bars[bars.length - 1];
  const title =
    last.date === today
      ? t("history.recentDays", { count: CHART_DAYS })
      : t("history.dayRange", { from: bars[0].name, to: last.name });
  const total = bars.reduce((sum, bar) => sum + bar.seconds, 0);
  return (
    <section className="space-y-2">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4">
        <h2 className="text-lg font-semibold">{title}</h2>
        <p className="text-sm text-muted-foreground tabular-nums">
          {t("history.periodTotal", { time: formatPlaytime(total, settings, t) })}
        </p>
      </div>
      <PlaytimeBars label={title} bars={bars} selectedDate={selectedDate} settings={settings} onSelect={onSelect} />
    </section>
  );
}
