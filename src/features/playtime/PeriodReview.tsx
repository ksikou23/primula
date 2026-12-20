import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { GameThumbnail } from "../games/GameThumbnail";
import { useGameTitle } from "../games/useGameTitle";
import { adjacentHistoryDates, availableHistoryDates, formatDay, localToday, parseLocalDate } from "./activity";
import { formatMonth, formatPeriodPart, periodParts, periodRange, type PeriodUnit, type ReviewPeriod } from "./period";
import { PlaytimeBars } from "./PlaytimeBars";
import type { PlaytimeDay } from "./PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "./playtime";

type PlaytimeTotal = { gameId: string; title: string | null; playtimeSeconds: number; days: number };

/** How long each game was played in a week, month or year. */
export function PeriodReview({
  unit,
  date,
  savedRevision,
  settings,
  onChange,
  onOpenGame,
}: {
  unit: PeriodUnit;
  date: string;
  /** Changes whenever playtime is saved, which loads the records again. */
  savedRevision: number;
  settings: PlaytimeSettings;
  onChange: (period: ReviewPeriod) => void;
  onOpenGame: (gameId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const gameTitle = useGameTitle();
  const range = periodRange(unit, date);
  const { from, to } = range;
  const [loaded, setLoaded] = useState<{ from: string; to: string; days: PlaytimeDay[]; games: PlaytimeTotal[] }>();
  const [error, setError] = useState<unknown>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      invoke<PlaytimeDay[]>("get_playtime_days", { gameId: null }),
      invoke<PlaytimeTotal[]>("get_playtime_totals", { from, to }),
    ])
      .then(([days, games]) => {
        if (cancelled) return;
        setLoaded({ from, to, days, games });
        setError(null);
      })
      .catch((reason: unknown) => {
        if (cancelled) return;
        console.error("Failed to load the playtime of a period:", reason);
        setError(reason);
      });
    return () => {
      cancelled = true;
    };
  }, [from, to, savedRevision]);

  if (error !== null) {
    return (
      <p role="alert" className="text-sm text-destructive">
        {t(error === "unsupported_platform" ? "history.unsupportedPlatform" : "history.loadError")}
      </p>
    );
  }
  if (!loaded) {
    return (
      <p role="status" className="text-sm text-muted-foreground">
        {t("history.loading")}
      </p>
    );
  }

  const today = localToday();
  const played = loaded.days.filter((day) => day.playtimeSeconds > 0);
  const dates = availableHistoryDates(
    played.map((day) => day.date),
    today,
  );
  const { previous } = adjacentHistoryDates(dates, from);
  const { next } = adjacentHistoryDates(dates, to);
  const title =
    unit === "week"
      ? t("history.dayRange", { from: formatDay(from, locale), to: formatDay(to, locale) })
      : unit === "month"
        ? formatMonth(from, locale)
        : new Intl.DateTimeFormat(locale, { year: "numeric" }).format(parseLocalDate(from));
  const shortLabel = new Intl.DateTimeFormat(
    locale,
    unit === "week" ? { weekday: "short" } : unit === "month" ? { day: "numeric" } : { month: "short" },
  );
  const inPeriod = played.filter((day) => day.date >= from && day.date <= to);
  const bars = periodParts(unit, range).map((part, index) => {
    // A month of a year holds all days that share its year and month.
    const prefix = unit === "year" ? part.slice(0, 7) : part;
    const seconds = inPeriod
      .filter((day) => day.date.startsWith(prefix))
      .reduce((sum, day) => sum + day.playtimeSeconds, 0);
    return {
      date: part,
      seconds,
      name: formatPeriodPart(unit, part, locale),
      label: unit !== "month" || index % 7 === 0 ? shortLabel.format(parseLocalDate(part)) : null,
      selectable: seconds > 0,
    };
  });
  const total = inPeriod.reduce((sum, day) => sum + day.playtimeSeconds, 0);
  const games = loaded.from === from && loaded.to === to ? loaded.games : null;
  const longest = games?.[0]?.playtimeSeconds ?? 0;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className="flex items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            aria-label={t("history.previousPeriod")}
            disabled={!previous}
            onClick={() => previous && onChange({ unit, date: previous })}
          >
            <ChevronLeft aria-hidden="true" />
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            aria-label={t("history.nextPeriod")}
            disabled={!next}
            onClick={() => next && onChange({ unit, date: next })}
          >
            <ChevronRight aria-hidden="true" />
          </Button>
        </div>
        <h2 className="text-lg font-semibold">{title}</h2>
        {total > 0 && (
          <p className="ml-auto text-sm text-muted-foreground tabular-nums">
            {t("history.periodTotal", { time: formatPlaytime(total, settings, t) })} ·{" "}
            {t("history.daysPlayed", { count: inPeriod.length })}
          </p>
        )}
      </div>
      {total === 0 ? (
        <p className="text-sm text-muted-foreground">{t("history.periodEmpty")}</p>
      ) : (
        <PlaytimeBars
          label={title}
          bars={bars}
          settings={settings}
          onSelect={(selected) => onChange({ unit: unit === "year" ? "month" : "day", date: selected })}
        />
      )}
      {games && games.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-lg font-semibold">{t("history.gamesPlayed")}</h2>
          <ol className="space-y-4">
            {games.map((game) => {
              const name = gameTitle(game.gameId, game.title) ?? t("games.unknownTitle");
              return (
                <li key={game.gameId} className="flex items-start gap-4">
                  <button
                    type="button"
                    className="w-9 shrink-0 rounded-md focus-visible:outline-2 focus-visible:outline-ring"
                    aria-label={t("games.openDetails", { title: name })}
                    onClick={() => onOpenGame(game.gameId)}
                  >
                    <GameThumbnail gameId={game.gameId} revision="" />
                  </button>
                  <div className="min-w-0 flex-1 space-y-2">
                    <div className="flex items-baseline justify-between gap-4">
                      <button
                        type="button"
                        className="min-w-0 break-words rounded-sm text-left font-medium underline-offset-4 hover:underline focus-visible:outline-2 focus-visible:outline-ring"
                        onClick={() => onOpenGame(game.gameId)}
                      >
                        {name}
                      </button>
                      <span className="shrink-0 tabular-nums">
                        <span className="font-medium">{formatPlaytime(game.playtimeSeconds, settings, t)}</span>
                        <span className="ml-3 text-sm text-muted-foreground">
                          {t("history.daysPlayed", { count: game.days })}
                        </span>
                      </span>
                    </div>
                    <div aria-hidden="true" className="h-2 overflow-hidden rounded-full bg-muted">
                      <div
                        className="h-full rounded-full bg-primary"
                        style={{ width: `${(game.playtimeSeconds / longest) * 100}%` }}
                      />
                    </div>
                  </div>
                </li>
              );
            })}
          </ol>
        </section>
      )}
    </div>
  );
}
