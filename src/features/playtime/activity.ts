export type ActivityRange = { start: number; end: number };

export function activityRanges(bytes: number[]): ActivityRange[] {
  if (bytes.length !== 180 || bytes.some((byte) => !Number.isInteger(byte) || byte < 0 || byte > 255)) {
    throw new Error("Invalid daily activity bitmap");
  }
  const ranges: ActivityRange[] = [];
  let start: number | null = null;
  for (let minute = 0; minute < 1440; minute++) {
    const active = (bytes[Math.floor(minute / 8)] & (1 << (minute % 8))) !== 0;
    if (active && start === null) {
      start = minute;
    } else if (!active && start !== null) {
      ranges.push({ start, end: minute });
      start = null;
    }
  }
  if (start !== null) {
    ranges.push({ start, end: 1440 });
  }
  return ranges;
}

export function formatMinute(minute: number): string {
  return `${Math.floor(minute / 60)
    .toString()
    .padStart(2, "0")}:${(minute % 60).toString().padStart(2, "0")}`;
}

/** Breaks up to this long are shown as one block. */
const JOINED_BREAK_MINUTES = 5;

/** The recorded ranges of a day with short breaks joined. */
export function activityBlocks(bytes: number[]): ActivityRange[] {
  const blocks: ActivityRange[] = [];
  for (const range of activityRanges(bytes)) {
    const last = blocks[blocks.length - 1];
    if (last && range.start - last.end <= JOINED_BREAK_MINUTES) last.end = range.end;
    else blocks.push({ ...range });
  }
  return blocks;
}

export function localToday(): string {
  return localDateString(new Date());
}

export function localDateString(date: Date): string {
  return `${date.getFullYear().toString().padStart(4, "0")}-${(date.getMonth() + 1).toString().padStart(2, "0")}-${date.getDate().toString().padStart(2, "0")}`;
}

export function parseLocalDate(date: string): Date {
  const [year, month, day] = date.split("-").map(Number);
  const result = new Date(0);
  result.setHours(12, 0, 0, 0);
  result.setFullYear(year, month - 1, day);
  return result;
}

/** The date the given number of days after another. */
export function addDays(date: string, days: number): string {
  const result = parseLocalDate(date);
  result.setDate(result.getDate() + days);
  return localDateString(result);
}

/** The consecutive days up to today that hold the date, counted back from today in steps of `count`. */
export function daysAround(date: string, today: string, count: number): string[] {
  let last = today;
  while (date <= addDays(last, -count)) last = addDays(last, -count);
  return Array.from({ length: count }, (_, index) => addDays(last, index - count + 1));
}

export function formatDay(date: string, locale: string): string {
  return new Intl.DateTimeFormat(locale, {
    year: date.slice(0, 4) === localToday().slice(0, 4) ? undefined : "numeric",
    month: "numeric",
    day: "numeric",
    weekday: "short",
  }).format(parseLocalDate(date));
}

export function availableHistoryDates(dates: string[], today: string): string[] {
  return [...new Set([...dates.filter((date) => date <= today), today])].sort();
}

export function adjacentHistoryDates(dates: string[], selected: string) {
  return {
    previous: dates.filter((date) => date < selected).pop(),
    next: dates.find((date) => date > selected),
  };
}
