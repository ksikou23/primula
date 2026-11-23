import assert from "node:assert/strict";
import test from "node:test";
import { sortGames, type SortableGame } from "../src/features/games/gameSorting.ts";

const games: SortableGame[] = [
  { gameId: "never", title: "おやすみ", furigana: null, lastPlayedAt: null, totalPlaytimeSeconds: 0 },
  { gameId: "older", title: "作品B", furigana: "さくひんびー", lastPlayedAt: "2025-01-01 00:00:00", totalPlaytimeSeconds: 600 },
  { gameId: "newer", title: "作品A", furigana: "あくひんえー", lastPlayedAt: "2025-02-01 00:00:00", totalPlaytimeSeconds: 1200 },
  { gameId: "more", title: "作品C", furigana: "かくひんしー", lastPlayedAt: null, totalPlaytimeSeconds: 1800 },
];

test("sorts recent playtime first and leaves never-played games at the end", () => {
  assert.deepEqual(
    sortGames(games, "recently_played", "ja", false).map((game) => game.gameId),
    ["newer", "older", "never", "more"],
  );
});

test("sorts UTC play times independently of daylight saving transitions", () => {
  const previousTimezone = process.env.TZ;
  process.env.TZ = "America/New_York";
  try {
    const times = [
      { ...games[0], gameId: "earlier", lastPlayedAt: "2026-03-08 02:30:00" },
      { ...games[1], gameId: "later", lastPlayedAt: "2026-03-08 03:00:00" },
    ];
    assert.deepEqual(sortGames(times, "recently_played", "ja", false).map((game) => game.gameId), ["later", "earlier"]);
  } finally {
    if (previousTimezone === undefined) delete process.env.TZ;
    else process.env.TZ = previousTimezone;
  }
});

test("keeps the existing registration order when selected", () => {
  assert.deepEqual(
    sortGames(games, "recently_registered", "ja", false).map((game) => game.gameId),
    ["never", "older", "newer", "more"],
  );
});

test("furigana order uses the displayed title when ErogameScape has no reading", () => {
  assert.deepEqual(
    sortGames(games, "furigana", "ja", false).map((game) => game.gameId),
    ["newer", "never", "more", "older"],
  );
});

test("furigana order distinguishes voiced and semi-voiced kana", () => {
  const readings = [
    { ...games[0], gameId: "pa", title: "A", furigana: "ぱ" },
    { ...games[0], gameId: "ba", title: "B", furigana: "ば" },
    { ...games[0], gameId: "ha", title: "C", furigana: "は" },
    { ...games[0], gameId: "ga", title: "D", furigana: "が" },
    { ...games[0], gameId: "ka", title: "E", furigana: "か" },
  ];
  assert.deepEqual(sortGames(readings, "furigana", "ja", false).map((game) => game.gameId), ["ka", "ga", "ha", "ba", "pa"]);
});

test("sorts titles by the active locale", () => {
  assert.deepEqual(
    sortGames(games, "title_ascending", "ja", false).map((game) => game.gameId),
    ["never", "newer", "older", "more"],
  );
});

test("title order distinguishes voiced and semi-voiced kana in both directions", () => {
  const titles = ["ぱ", "ば", "は", "が", "か"].map((title, index) => ({
    ...games[0],
    gameId: String(index),
    title,
  }));
  assert.deepEqual(sortGames(titles, "title_ascending", "ja", false).map((game) => game.title), ["か", "が", "は", "ば", "ぱ"]);
  assert.deepEqual(sortGames(titles, "title_ascending", "ja", true).map((game) => game.title), ["ぱ", "ば", "は", "が", "か"]);
});

test("sorts total playtime descending without mutating the source array", () => {
  const sorted = sortGames(games, "total_playtime_descending", "ja", false);
  assert.deepEqual(sorted.map((game) => game.gameId), ["more", "newer", "older", "never"]);
  assert.deepEqual(games.map((game) => game.gameId), ["never", "older", "newer", "more"]);
});

test("reverses each sort while keeping games without a last play time at the end", () => {
  assert.deepEqual(sortGames(games, "recently_registered", "ja", true).map((game) => game.gameId), ["more", "newer", "older", "never"]);
  assert.deepEqual(sortGames(games, "recently_played", "ja", true).map((game) => game.gameId), ["older", "newer", "never", "more"]);
  assert.deepEqual(sortGames(games, "total_playtime_descending", "ja", true).map((game) => game.gameId), ["never", "older", "newer", "more"]);
  assert.deepEqual(sortGames(games, "title_ascending", "ja", true).map((game) => game.gameId), ["more", "older", "newer", "never"]);
  assert.deepEqual(sortGames(games, "furigana", "ja", true).map((game) => game.gameId), ["older", "more", "never", "newer"]);
});
