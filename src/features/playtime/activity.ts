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

export function activityTicks(zoom: number): number[] {
  const step = zoom >= 16 ? 30 : zoom >= 8 ? 60 : zoom >= 4 ? 90 : zoom >= 2 ? 180 : 360;
  return Array.from({ length: 1440 / step + 1 }, (_, index) => index * step);
}

export function visibleAxisRange(left: number, width: number, axisWidth: number) {
  const start = Math.min(left, Math.max(0, axisWidth - width));
  return { left: start, right: Math.min(axisWidth, start + width) };
}

export function centeredScrollLeft(center: number, width: number, axisWidth: number): number {
  return Math.min(Math.max(0, axisWidth - width), Math.max(0, center * axisWidth - width / 2));
}

export function resizedScrollLeft(
  previous: { left: number; width: number; axisWidth: number },
  width: number,
  axisWidth: number,
): number {
  const range = visibleAxisRange(previous.left, previous.width, previous.axisWidth);
  return centeredScrollLeft((range.left + range.right) / 2 / previous.axisWidth, width, axisWidth);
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

export function availableHistoryDates(dates: string[], today: string): string[] {
  return [...new Set([...dates.filter((date) => date <= today), today])].sort();
}

export function adjacentHistoryDates(dates: string[], selected: string) {
  return {
    previous: dates.filter((date) => date < selected).pop(),
    next: dates.find((date) => date > selected),
  };
}
