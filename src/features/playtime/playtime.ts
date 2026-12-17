import type { TFunction } from "i18next";

export const displayFormats = ["language", "japanese", "english", "colon"] as const;
export type DisplayFormat = (typeof displayFormats)[number];

export const idleTimeoutMinutes = [10, 15, 30, 60, 90, 120, 180, 240] as const;
/** Matches `DEFAULT_IDLE_TIMEOUT_MINUTES` in the backend. */
export const defaultIdleTimeoutMinutes = 30;
export const idleGraceMinutes = [0, 1, 3, 5, 10, 15, 30] as const;

/** Whether time without input counts as playtime until the user reviews it. */
export type IdleHandling = "exclude" | "include";

export type PlaytimeSettings = {
  activeOnly: boolean;
  displayDays: boolean;
  displayFormat: DisplayFormat;
  idleDetection?: boolean;
  idleTimeoutMinutes?: number | null;
  idleGraceMinutes?: number;
  idleHandling?: IdleHandling;
  idleReviewRequired?: boolean;
  idleCountMouseMovement?: boolean;
};

export type PlaytimeMode = "inherit" | "running" | "active";

export type PlaytimeGame = {
  gameId: string;
  mode: PlaytimeMode;
};

export type PlaytimeStatus = {
  games: {
    gameId: string;
    totalSeconds: number;
    sessionSeconds: number;
    /** Time since the last input, added once the user acts again. */
    unconfirmedSeconds: number;
    /** Time in the current period without input that is left out of playtime, or all of it when included. */
    idleSeconds: number;
  }[];
  notices: {
    id: number;
    kind: "detection_failed" | "detection_recovered" | "save_failed" | "save_recovered";
  }[];
  shutdownFailed: boolean;
  inputIdle: boolean;
  /** The last input before the current period without input. */
  idleSince: string | null;
  idleHandling: IdleHandling | null;
};

/** A stored period in which a counted game received no input. */
export type IdlePeriod = {
  periodId: number;
  gameId: string;
  title: string | null;
  lastInputAt: string;
  startedAt: string;
  endedAt: string;
  handling: IdleHandling;
  reviewRequired: boolean;
  /** The minutes first offered when choosing what to keep, ending nearest the grace time after the last input. */
  suggestedMinutes: number;
  status: "open" | "unreviewed" | "reviewed";
  /** Counted time in each minute from the minute `startedAt` falls in. */
  slotMilliseconds: number[];
  /** How many minutes from the start are kept in playtime. */
  keptMinutes: number;
};

export function idlePeriodSeconds(period: IdlePeriod, from = 0, to = period.slotMilliseconds.length): number {
  return Math.floor(period.slotMilliseconds.slice(from, to).reduce((sum, value) => sum + value, 0) / 1000);
}

/** The time up to which the first `keptMinutes` minutes of the period reach. */
export function idlePeriodCut(period: IdlePeriod, keptMinutes: number): Date {
  if (keptMinutes <= 0) return new Date(period.startedAt);
  if (keptMinutes >= period.slotMilliseconds.length) return new Date(period.endedAt);
  const base = new Date(period.startedAt);
  base.setSeconds(0, 0);
  return new Date(base.getTime() + keptMinutes * 60_000);
}

/** Formats a time of day, with the date when it is not today. */
export function formatClock(value: string | Date, locale: string): string {
  const date = typeof value === "string" ? new Date(value) : value;
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() && date.getMonth() === now.getMonth() && date.getDate() === now.getDate();
  return new Intl.DateTimeFormat(locale, {
    ...(sameDay ? {} : { month: "numeric", day: "numeric" }),
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function formatIdleTimeout(minutes: number, t: TFunction): string {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return t("playtime.idleTimeoutMinutes", { minutes });
  if (rest === 0) return t("playtime.idleTimeoutHours", { hours });
  return t("playtime.idleTimeoutHoursMinutes", { hours, minutes: rest });
}

/** Formats how long a game usually takes, to the half hour, with how much of it was played. */
export function formatTypicalPlaytime(minutes: number, playedSeconds: number, t: TFunction): string {
  const typical =
    minutes < 60
      ? t("playtime.typicalMinutes", { minutes })
      : t("playtime.typicalHours", { hours: Math.round(minutes / 30) / 2 });
  const percent = Math.floor((playedSeconds / (minutes * 60)) * 100);
  return percent > 100 ? typical : t("playtime.typicalProgress", { typical, percent });
}

export function formatPlaytime(seconds: number, settings: PlaytimeSettings, t: TFunction): string {
  const minutes = Math.floor((seconds + 30) / 60);
  const days = settings.displayDays ? Math.floor(minutes / 1440) : 0;
  const hours = Math.floor((minutes - days * 1440) / 60);
  const formattedMinutes = (minutes % 60).toString().padStart(2, "0");
  if (settings.displayFormat === "colon") {
    const formattedHours = days > 0 ? hours.toString().padStart(2, "0") : hours.toString();
    const time = `${formattedHours}:${formattedMinutes}`;
    return days > 0 ? t("playtime.colonDays", { days, time }) : time;
  }
  const lng = settings.displayFormat === "japanese" ? "ja" : settings.displayFormat === "english" ? "en" : undefined;
  if (minutes < 60) {
    return t("playtime.minutes", { minutes, lng });
  }
  return days > 0
    ? t("playtime.daysHoursMinutes", { days, hours, minutes: formattedMinutes, lng })
    : t("playtime.hoursMinutes", { hours, minutes: formattedMinutes, lng });
}
