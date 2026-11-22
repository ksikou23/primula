import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CalendarIcon, ChevronLeft, ChevronRight } from "lucide-react";
import { differenceInCalendarDays, format } from "date-fns";
import { enUS, ja } from "date-fns/locale";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { ActivityChart } from "./ActivityChart";
import { adjacentHistoryDates, availableHistoryDates, localDateString, localToday, parseLocalDate } from "./activity";
import type { PlaytimeSettings } from "./playtime";
import { historyNeedsUpdate, type PlaytimeSaved } from "./usePlaytimeSaved";

export type DailyActivity = {
  gameId: string;
  title: string;
  playtimeSeconds: number;
  activityMinutes: number[];
};

type History = {
  date: string;
  activities: DailyActivity[];
};

type State = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; history: History; settings: PlaytimeSettings };

type DatesState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; dates: string[]; today: string; gameId: string | undefined; revision: number };

export function PlaytimeHistory({ gameId, saved }: {
  gameId?: string;
  saved: PlaytimeSaved;
}) {
  const { t, i18n } = useTranslation();
  const [date, setDate] = useState<string | null>(null);
  const [today, setToday] = useState(localToday);
  const [calendarOpen, setCalendarOpen] = useState(false);
  const [calendarMonth, setCalendarMonth] = useState<{ selectedDate: string; month: Date } | null>(null);
  const [datesState, setDatesState] = useState<DatesState>({ status: "loading" });
  const [datesRetry, setDatesRetry] = useState(0);
  const [request, setRequest] = useState<{ date: string | null; version: number }>({ date: null, version: 0 });
  const [state, setState] = useState<State>({ status: "loading" });
  const lastRevision = useRef(0);
  const previousToday = useRef(today);
  const rolloverFrom = useRef<string | null>(null);
  const calendarRef = useRef<HTMLDivElement>(null);
  const keyboardFocus = useRef<string | null>(null);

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
    invoke<string[]>("get_playtime_history_dates", { gameId: gameId ?? null }).then((dates) => {
      if (!cancelled) {
        setDatesState({ status: "loaded", dates: availableHistoryDates(dates, today), today, gameId, revision: saved.revision });
      }
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load playtime history dates:", error);
        setDatesState({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, today, saved.initialized, saved.revision, datesRetry]);

  useEffect(() => {
    if (datesState.status !== "error" || datesState.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => setDatesRetry((value) => value + 1), 10_000);
    return () => window.clearTimeout(timer);
  }, [datesState]);

  useEffect(() => {
    if (!saved.initialized) return;
    let cancelled = false;
    setState((current) => current.status === "error" ? { status: "loading" } : current);
    Promise.all([
      invoke<History>("get_playtime_history", { gameId: gameId ?? null, date: request.date }),
      invoke<PlaytimeSettings>("get_playtime_settings"),
    ]).then(([history, settings]) => {
      if (!cancelled) {
        setState({ status: "loaded", history, settings });
        if (request.date === null) setDate(history.date);
      }
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load playtime history:", error);
        setState({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, request, saved.initialized]);

  useEffect(() => {
    if (lastRevision.current === saved.revision) return;
    const needsUpdate = historyNeedsUpdate(saved, lastRevision.current, date);
    lastRevision.current = saved.revision;
    if (needsUpdate) {
      setRequest((current) => ({ date, version: current.version + 1 }));
    }
  }, [date, saved]);

  useEffect(() => {
    if (state.status !== "error" || state.error === "not_found" || state.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => {
      setRequest((current) => ({ date, version: current.version + 1 }));
    }, 10_000);
    return () => window.clearTimeout(timer);
  }, [date, state]);

  useEffect(() => {
    if (previousToday.current !== today) {
      rolloverFrom.current = rolloverFrom.current ?? previousToday.current;
      previousToday.current = today;
    }
    if (rolloverFrom.current === null || date === null || datesState.status !== "loaded" ||
      datesState.today !== today || datesState.gameId !== gameId || datesState.revision !== saved.revision) return;
    if (date === rolloverFrom.current && !datesState.dates.includes(date)) {
      setDate(today);
      setRequest((current) => ({ date: today, version: current.version + 1 }));
    }
    rolloverFrom.current = null;
  }, [date, datesState, gameId, saved.revision, today]);

  const selectedDate = date ?? (state.status === "loaded" ? state.history.date : today);
  const current = state.status === "loaded" && state.history.date === selectedDate ? state : null;
  const dates = datesState.status === "loaded" && datesState.today === today && datesState.gameId === gameId
    ? datesState.dates : [];
  const availableDates = new Set(dates);
  const { previous, next } = adjacentHistoryDates(dates, selectedDate);

  useEffect(() => {
    const target = keyboardFocus.current;
    if (!target) return;
    keyboardFocus.current = null;
    const button = calendarRef.current?.querySelector<HTMLButtonElement>(`td[data-day="${target}"] button`);
    if (button) {
      button.focus();
    } else {
      console.error("Failed to focus calendar date:", target);
    }
  }, [calendarMonth]);

  function selectDate(value: string) {
    if (!availableDates.has(value) || value > localToday()) return;
    setDate(value);
    if (value !== date) {
      setRequest((current) => ({ date: value, version: current.version + 1 }));
    }
  }

  function changeCalendarOpen(open: boolean) {
    setCalendarOpen(open);
    if (!open) {
      setCalendarMonth(null);
      keyboardFocus.current = null;
    }
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" size="sm" aria-label={t("history.previousDay")}
          disabled={!previous} onClick={() => previous && selectDate(previous)}>
          <ChevronLeft aria-hidden="true" />
        </Button>
        <Popover open={calendarOpen} onOpenChange={changeCalendarOpen}>
          <PopoverTrigger render={<Button type="button" variant="outline" size="sm" aria-label={t("history.date", { date: selectedDate })} disabled={dates.length === 0} />}>
            <CalendarIcon aria-hidden="true" />
            {selectedDate}
          </PopoverTrigger>
          <PopoverContent className="w-auto p-0" align="start" ref={calendarRef} onKeyDownCapture={(event) => {
            if ((event.key !== "ArrowLeft" && event.key !== "ArrowRight") ||
              event.shiftKey || event.ctrlKey || event.altKey || event.metaKey ||
              !(event.target instanceof HTMLElement)) return;
            const day = event.target.closest("td[data-day]")?.getAttribute("data-day");
            if (!day) return;
            const adjacent = adjacentHistoryDates(dates, day);
            const target = event.key === "ArrowLeft" ? adjacent.previous : adjacent.next;
            // DayPicker searches at most 366 days through disabled dates.
            if (target && Math.abs(differenceInCalendarDays(parseLocalDate(target), parseLocalDate(day))) > 366) {
              event.preventDefault();
              event.stopPropagation();
              keyboardFocus.current = target;
              setCalendarMonth({ selectedDate, month: parseLocalDate(target) });
            }
          }}>
            <Calendar
              key={selectedDate}
              mode="single"
              required
              captionLayout="dropdown"
              selected={parseLocalDate(selectedDate)}
              month={calendarMonth?.selectedDate === selectedDate ? calendarMonth.month : parseLocalDate(selectedDate)}
              onMonthChange={(month) => setCalendarMonth({ selectedDate, month })}
              startMonth={parseLocalDate(dates[0] ?? today)}
              endMonth={parseLocalDate(today)}
              locale={i18n.resolvedLanguage === "ja" ? ja : enUS}
              labels={i18n.resolvedLanguage === "ja" ? {
                labelNav: () => t("history.calendarNavigation"),
                labelPrevious: () => t("history.previousMonth"),
                labelNext: () => t("history.nextMonth"),
                labelMonthDropdown: () => t("history.calendarMonth"),
                labelYearDropdown: () => t("history.calendarYear"),
                labelDayButton: (value, modifiers) => [
                  modifiers.today && t("history.calendarToday"),
                  format(value, "PPPP", { locale: ja }),
                  modifiers.selected && t("history.calendarSelected"),
                ].filter(Boolean).join("、"),
              } : undefined}
              disabled={(value) => !availableDates.has(localDateString(value))}
              onSelect={(value) => {
                selectDate(localDateString(value));
                changeCalendarOpen(false);
              }}
              autoFocus
            />
          </PopoverContent>
        </Popover>
        <Button type="button" variant="outline" size="sm" aria-label={t("history.nextDay")}
          disabled={!next} onClick={() => next && selectDate(next)}>
          <ChevronRight aria-hidden="true" />
        </Button>
      </div>
      {datesState.status === "error" && datesState.error !== "unsupported_platform" &&
        <p role="alert" className="text-sm text-destructive">{t("history.datesLoadError")}</p>}
      <p className="text-xs text-muted-foreground">{t("history.savedOnly")}</p>
      {state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.error === "not_found" ? "history.gameNotFound" :
            state.error === "unsupported_platform" ? "history.unsupportedPlatform" : "history.loadError")}
        </p>
      ) : !current ? (
        <p role="status" className="text-sm text-muted-foreground">{t("history.loading")}</p>
      ) : current.history.activities.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("history.empty")}</p>
      ) : (
        <ActivityChart key={selectedDate} activities={current.history.activities} settings={current.settings} />
      )}
    </div>
  );
}
