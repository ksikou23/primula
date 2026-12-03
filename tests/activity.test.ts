import assert from "node:assert/strict";
import test from "node:test";
import {
  activityRanges,
  activityTicks,
  adjacentHistoryDates,
  availableHistoryDates,
  centeredScrollLeft,
  formatMinute,
  localDateString,
  parseLocalDate,
  resizedScrollLeft,
  visibleAxisRange,
} from "../src/features/playtime/activity.ts";

test("decodes and merges recorded minutes including both day boundaries", () => {
  const bytes = Array<number>(180).fill(0);
  for (const minute of [0, 7, 8, 9, 60, 1438, 1439]) {
    bytes[Math.floor(minute / 8)] |= 1 << (minute % 8);
  }
  assert.deepEqual(activityRanges(bytes), [
    { start: 0, end: 1 },
    { start: 7, end: 10 },
    { start: 60, end: 61 },
    { start: 1438, end: 1440 },
  ]);
  assert.equal(formatMinute(1440), "24:00");
  assert.deepEqual(activityRanges(Array<number>(180).fill(255)), [{ start: 0, end: 1440 }]);
  assert.deepEqual(activityRanges(Array<number>(180).fill(0)), []);
  assert.throws(() => activityRanges([0]));
  assert.throws(() => activityRanges([...Array<number>(179).fill(0), 256]));
});

test("available history dates include today and skip empty or future dates", () => {
  const dates = availableHistoryDates(["2026-01-03", "2026-01-01", "2026-01-03", "2026-01-07"], "2026-01-05");
  assert.deepEqual(dates, ["2026-01-01", "2026-01-03", "2026-01-05"]);
  assert.deepEqual(adjacentHistoryDates(dates, "2026-01-03"), { previous: "2026-01-01", next: "2026-01-05" });
  assert.deepEqual(adjacentHistoryDates(dates, "2026-01-01"), { previous: undefined, next: "2026-01-03" });
  assert.deepEqual(availableHistoryDates([], "2026-01-05"), ["2026-01-05"]);
});

test("calendar dates round-trip as local dates including early years", () => {
  for (const date of ["0001-01-01", "0099-12-31", "2024-02-29", "2026-12-31"]) {
    assert.equal(localDateString(parseLocalDate(date)), date);
  }
});

test("uses 3-hour and 90-minute ticks at 2x and 4x zoom", () => {
  assert.deepEqual(activityTicks(2).map(formatMinute), [
    "00:00",
    "03:00",
    "06:00",
    "09:00",
    "12:00",
    "15:00",
    "18:00",
    "21:00",
    "24:00",
  ]);
  assert.deepEqual(activityTicks(4).map(formatMinute), [
    "00:00",
    "01:30",
    "03:00",
    "04:30",
    "06:00",
    "07:30",
    "09:00",
    "10:30",
    "12:00",
    "13:30",
    "15:00",
    "16:30",
    "18:00",
    "19:30",
    "21:00",
    "22:30",
    "24:00",
  ]);
  assert.equal(activityTicks(1)[1], 360);
  assert.equal(activityTicks(8)[1], 60);
});

test("uses 30-minute ticks across the day at 16x zoom", () => {
  const ticks = activityTicks(16);
  assert.equal(ticks.length, 49);
  assert.equal(formatMinute(ticks[0]), "00:00");
  assert.equal(formatMinute(ticks[1]), "00:30");
  assert.equal(formatMinute(ticks[48]), "24:00");
  assert.ok(ticks.slice(1).every((minute, index) => minute - ticks[index] === 30));
});

test("clamps the visible range to the axis after zooming out", () => {
  assert.deepEqual(visibleAxisRange(15, 768, 768), { left: 0, right: 768 });
  assert.deepEqual(visibleAxisRange(1000, 768, 1536), { left: 768, right: 1536 });
  assert.deepEqual(visibleAxisRange(100, 768, 1536), { left: 100, right: 868 });
});

test("keeps the viewed center while zooming and clamps the day boundaries", () => {
  assert.equal(centeredScrollLeft(0.75, 768, 3072), 1920);
  assert.equal(centeredScrollLeft(0.75, 768, 1536), 768);
  assert.equal(centeredScrollLeft(0, 768, 3072), 0);
  assert.equal(centeredScrollLeft(1, 768, 3072), 2304);
  assert.equal(centeredScrollLeft(0.75, 768, 768), 0);
});

test("keeps the viewed center while resizing and clamps the day boundaries", () => {
  assert.equal(resizedScrollLeft({ left: 500, width: 500, axisWidth: 2000 }, 750, 3000), 750);
  assert.equal(resizedScrollLeft({ left: 750, width: 750, axisWidth: 3000 }, 500, 2000), 500);
  assert.equal(resizedScrollLeft({ left: 0, width: 500, axisWidth: 2000 }, 750, 750), 0);
  assert.equal(resizedScrollLeft({ left: 1500, width: 500, axisWidth: 2000 }, 750, 750), 0);
});
