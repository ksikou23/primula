import type { TFunction } from "i18next";

export const displayFormats = ["language", "japanese", "english", "colon"] as const;
export type DisplayFormat = typeof displayFormats[number];

export type PlaytimeSettings = {
  activeOnly: boolean;
  individualEnabled: boolean;
  displayDays: boolean;
  displayFormat: DisplayFormat;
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
  }[];
  notices: {
    id: number;
    kind: "detection_failed" | "detection_recovered" | "save_failed" | "save_recovered";
  }[];
  shutdownFailed: boolean;
};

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
  const lng = settings.displayFormat === "japanese" ? "ja"
    : settings.displayFormat === "english" ? "en" : undefined;
  if (minutes < 60) {
    return t("playtime.minutes", { minutes, lng });
  }
  return days > 0
    ? t("playtime.daysHoursMinutes", { days, hours, minutes: formattedMinutes, lng })
    : t("playtime.hoursMinutes", { hours, minutes: formattedMinutes, lng });
}
