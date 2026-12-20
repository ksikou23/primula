import { endOfMonth, endOfWeek, endOfYear, startOfMonth, startOfWeek, startOfYear } from "date-fns";
import { addDays, formatDay, localDateString, parseLocalDate } from "./activity";

export const periodUnits = ["week", "month", "year"] as const;
export type PeriodUnit = (typeof periodUnits)[number];

/** What the review shows: a day, or the period of the unit that holds the date. */
export type ReviewPeriod = { unit: "day" | PeriodUnit; date: string };

const bounds = {
  // Weeks start on Sunday, as in the calendar of the daily review.
  week: [startOfWeek, endOfWeek],
  month: [startOfMonth, endOfMonth],
  year: [startOfYear, endOfYear],
} as const;

/** The first and last day of the period that holds the date. */
export function periodRange(unit: PeriodUnit, date: string): { from: string; to: string } {
  const [start, end] = bounds[unit];
  const day = parseLocalDate(date);
  return { from: localDateString(start(day)), to: localDateString(end(day)) };
}

/** The first days of the parts a period is charted in: its days, or the months of a year. */
export function periodParts(unit: PeriodUnit, { from, to }: { from: string; to: string }): string[] {
  if (unit === "year") {
    return Array.from(
      { length: 12 },
      (_, month) => `${from.slice(0, 4)}-${(month + 1).toString().padStart(2, "0")}-01`,
    );
  }
  const days = [];
  for (let day = from; day <= to; day = addDays(day, 1)) days.push(day);
  return days;
}

export function formatMonth(date: string, locale: string): string {
  return new Intl.DateTimeFormat(locale, { year: "numeric", month: "long" }).format(parseLocalDate(date));
}

export function formatPeriodPart(unit: PeriodUnit, date: string, locale: string): string {
  return unit === "year" ? formatMonth(date, locale) : formatDay(date, locale);
}
