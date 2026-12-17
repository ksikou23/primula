import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { DayTimeline } from "./DayTimeline";
import { IdlePeriodList } from "./IdlePeriods";
import { PlaytimeHistoryDateSelector } from "./PlaytimeHistoryDateSelector";
import { availableHistoryDates, localToday } from "./activity";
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

type State =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "loaded"; history: History; settings: PlaytimeSettings };

type DatesState =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "loaded"; dates: string[]; today: string; gameId: string | undefined; revision: number };

export function PlaytimeHistory({
  gameId,
  saved,
  initialHistory,
  initialSettings,
  initialSavedRevision,
}: {
  gameId?: string;
  saved: PlaytimeSaved;
  initialHistory?: History;
  initialSettings?: PlaytimeSettings;
  initialSavedRevision?: number;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [date, setDate] = useState<string | null>(() => initialHistory?.date ?? null);
  const [today, setToday] = useState(localToday);
  const [datesState, setDatesState] = useState<DatesState>({ status: "loading" });
  const [datesRetry, setDatesRetry] = useState(0);
  const [request, setRequest] = useState<{ date: string | null; version: number; dateChange: boolean }>({
    date: null,
    version: 0,
    dateChange: false,
  });
  const [state, setState] = useState<State>(() =>
    initialHistory && initialSettings
      ? { status: "loaded", history: initialHistory, settings: initialSettings }
      : { status: "loading" },
  );
  const [seeded] = useState(() => Boolean(initialHistory && initialSettings));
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
    invoke<string[]>("get_playtime_history_dates", { gameId: gameId ?? null })
      .then((dates) => {
        if (!cancelled) {
          setDatesState({
            status: "loaded",
            dates: availableHistoryDates(dates, today),
            today,
            gameId,
            revision: saved.revision,
          });
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load playtime history dates:", error);
          setDatesState({ status: "error", error });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [gameId, today, saved.initialized, saved.revision, datesRetry]);

  useEffect(() => {
    if (datesState.status !== "error" || datesState.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => setDatesRetry((value) => value + 1), 10_000);
    return () => window.clearTimeout(timer);
  }, [datesState]);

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
      datesState.status !== "loaded" ||
      datesState.today !== today ||
      datesState.gameId !== gameId ||
      datesState.revision !== saved.revision
    )
      return;
    if (date === rolloverFrom.current && !datesState.dates.includes(date)) {
      setDate(today);
      setRequest((current) => ({ date: today, version: current.version + 1, dateChange: false }));
    }
    rolloverFrom.current = null;
  }, [date, datesState, gameId, saved.revision, today]);

  const selectedDate = date ?? (state.status === "loaded" ? state.history.date : today);
  const current = state.status === "loaded" && state.history.date === selectedDate ? state : null;
  const dates =
    datesState.status === "loaded" && datesState.today === today && datesState.gameId === gameId
      ? datesState.dates
      : [];
  const activities = current && current.history.activities.length > 0 ? current.history.activities : null;
  const settings = initialSettings ?? current?.settings;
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
    <div className="space-y-6">
      {datesState.status === "error" && datesState.error !== "unsupported_platform" && (
        <p role="alert" className="text-sm text-destructive">
          {t("history.datesLoadError")}
        </p>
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
        <DayTimeline activities={activities} settings={settings} showGames={gameId === undefined} />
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
