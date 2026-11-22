import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronLeft, ChevronRight, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ActivityChart } from "./ActivityChart";
import { localToday, shiftDate } from "./activity";
import type { PlaytimeSettings } from "./playtime";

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

export function PlaytimeHistory({ gameId, onRefresh }: {
  gameId?: string;
  onRefresh?: () => void;
}) {
  const { t } = useTranslation();
  const [date, setDate] = useState<string | null>(null);
  const [today, setToday] = useState(localToday);
  const [dateError, setDateError] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [state, setState] = useState<State>({ status: "loading" });

  useEffect(() => {
    const timer = window.setInterval(() => setToday(localToday()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      invoke<History>("get_playtime_history", { gameId: gameId ?? null, date }),
      invoke<PlaytimeSettings>("get_playtime_settings"),
    ]).then(([history, settings]) => {
      if (!cancelled) {
        setState({ status: "loaded", history, settings });
        if (date === null) setDate(history.date);
      }
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load playtime history:", error);
        setState({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, date, refresh]);

  const selectedDate = date ?? (state.status === "loaded" ? state.history.date : today);
  const current = state.status === "loaded" && state.history.date === selectedDate ? state : null;

  function selectDate(value: string) {
    if (!value) {
      return;
    }
    if (/^\d{4}-\d{2}-\d{2}$/.test(value) && value >= "0001-01-01" && value <= localToday()) {
      setDateError(false);
      setDate(value);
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
        <Button type="button" variant="outline" size="sm" onClick={() => {
          setRefresh((value) => value + 1);
          onRefresh?.();
        }}>
          <RefreshCw aria-hidden="true" />{t("history.refresh")}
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
