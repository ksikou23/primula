import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ActivityChart } from "./ActivityChart";
import { localToday, shiftDate } from "./activity";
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

export function PlaytimeHistory({ gameId, saved }: {
  gameId?: string;
  saved: PlaytimeSaved;
}) {
  const { t } = useTranslation();
  const [date, setDate] = useState<string | null>(null);
  const [today, setToday] = useState(localToday);
  const [dateError, setDateError] = useState(false);
  const [request, setRequest] = useState<{ date: string | null; version: number }>({ date: null, version: 0 });
  const [state, setState] = useState<State>({ status: "loading" });
  const lastRevision = useRef(0);

  useEffect(() => {
    const timer = window.setInterval(() => setToday(localToday()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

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

  const selectedDate = date ?? (state.status === "loaded" ? state.history.date : today);
  const current = state.status === "loaded" && state.history.date === selectedDate ? state : null;

  function selectDate(value: string) {
    if (!value) {
      return;
    }
    if (/^\d{4}-\d{2}-\d{2}$/.test(value) && value >= "0001-01-01" && value <= localToday()) {
      setDateError(false);
      setDate(value);
      if (value !== date) {
        setRequest((current) => ({ date: value, version: current.version + 1 }));
      }
    } else {
      setDateError(true);
    }
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" size="sm" aria-label={t("history.previousDay")}
          disabled={selectedDate <= "0001-01-01"} onClick={() => selectDate(shiftDate(selectedDate, -1))}>
          <ChevronLeft aria-hidden="true" />
        </Button>
        <Input type="date" className="w-auto" min="0001-01-01" max={today} value={selectedDate}
          aria-label={t("history.date")} onChange={(event) => selectDate(event.target.value)} />
        <Button type="button" variant="outline" size="sm" aria-label={t("history.nextDay")}
          disabled={selectedDate >= today} onClick={() => selectDate(shiftDate(selectedDate, 1))}>
          <ChevronRight aria-hidden="true" />
        </Button>
      </div>
      {dateError && <p role="alert" className="text-sm text-destructive">{t("history.invalidDate")}</p>}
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
