import assert from "node:assert/strict";
import test from "node:test";
import {
  addDays,
  daysAround,
  activityBlocks,
  activityRanges,
  adjacentHistoryDates,
  availableHistoryDates,
  formatMinute,
  localDateString,
  parseLocalDate,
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

test("joins short breaks in the recorded ranges", () => {
  const bytes = Array<number>(180).fill(0);
  for (const [start, end] of [
    [600, 620],
    [625, 640],
    [646, 650],
  ])
    for (let minute = start; minute < end; minute++) bytes[Math.floor(minute / 8)] |= 1 << (minute % 8);
  assert.deepEqual(activityBlocks(bytes), [
    { start: 600, end: 640 },
    { start: 646, end: 650 },
  ]);
});

test("finds the block of days that holds a date", () => {
  assert.equal(addDays("2026-03-01", -1), "2026-02-28");
  const recent = daysAround("2026-01-30", "2026-01-30", 30);
  assert.deepEqual([recent.length, recent[0], recent[29]], [30, "2026-01-01", "2026-01-30"]);
  assert.equal(daysAround("2026-01-01", "2026-01-30", 30)[29], "2026-01-30");
  assert.equal(daysAround("2025-12-31", "2026-01-30", 30)[29], "2025-12-31");
});
