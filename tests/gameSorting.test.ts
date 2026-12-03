import assert from "node:assert/strict";
import test from "node:test";
import { prioritizeRunningGames, sortGames, type SortableGame } from "../src/features/games/gameSorting.ts";

const games: SortableGame[] = [
  {
    gameId: "never",
    title: "おやすみ",
    furigana: null,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 0,
  },
  {
    gameId: "older",
    title: "作品B",
    furigana: "さくひんびー",
    releaseDate: null,
    lastPlayedAt: "2025-01-01 00:00:00",
    totalPlaytimeSeconds: 600,
  },
  {
    gameId: "newer",
    title: "作品A",
    furigana: "あくひんえー",
    releaseDate: null,
    lastPlayedAt: "2025-02-01 00:00:00",
    totalPlaytimeSeconds: 1200,
  },
  {
    gameId: "more",
    title: "作品C",
    furigana: "かくひんしー",
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 1800,
  },
];

test("prioritizes running games while preserving the selected sort in both groups", () => {
  for (const reversed of [false, true]) {
    const sorted = sortGames(games, "recently_registered", "ja", reversed);
    const running = new Set(["older", "more"]);
    assert.deepEqual(
      prioritizeRunningGames(sorted, running).map((game) => game.gameId),
      reversed ? ["more", "older", "newer", "never"] : ["older", "more", "never", "newer"],
    );
    assert.deepEqual(prioritizeRunningGames(sorted, new Set()), sorted);
  }
});

test("sorts release dates in both directions while keeping unknown dates last and ties by title", () => {
  const releases = [
    { ...games[0], gameId: "unknown-b", title: "B" },
    { ...games[0], gameId: "old", title: "Old", releaseDate: "2020-01-01" },
    { ...games[0], gameId: "same-b", title: "B", releaseDate: "2026-04-01" },
    { ...games[0], gameId: "future", title: "Future", releaseDate: "2040-01-01" },
    { ...games[0], gameId: "unknown-a", title: "A" },
    { ...games[0], gameId: "same-a", title: "A", releaseDate: "2026-04-01" },
  ];
  assert.deepEqual(
    sortGames(releases, "release_date_descending", "en", false).map((game) => game.gameId),
    ["future", "same-a", "same-b", "old", "unknown-a", "unknown-b"],
  );
  assert.deepEqual(
    sortGames(releases, "release_date_descending", "en", true).map((game) => game.gameId),
    ["old", "same-a", "same-b", "future", "unknown-a", "unknown-b"],
  );
});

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
    assert.deepEqual(
      sortGames(times, "recently_played", "ja", false).map((game) => game.gameId),
      ["later", "earlier"],
    );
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
  assert.deepEqual(
    sortGames(readings, "furigana", "ja", false).map((game) => game.gameId),
    ["ka", "ga", "ha", "ba", "pa"],
  );
});

test("sorts titles by the active locale", () => {
  assert.deepEqual(
    sortGames(games, "title_ascending", "ja", false).map((game) => game.gameId),
    ["never", "newer", "older", "more"],
  );
});

test("sorts missing titles using their translated display text", () => {
  const items = [
    { ...games[0], gameId: "missing", title: null },
    { ...games[0], gameId: "real", title: "Unknown title" },
    { ...games[0], gameId: "middle", title: "Middle" },
  ];
  assert.deepEqual(
    sortGames(items, "title_ascending", "en", false, "Unknown title").map((game) => game.gameId),
    ["middle", "missing", "real"],
  );
  assert.deepEqual(
    sortGames(items, "furigana", "en", false, "Unknown title").map((game) => game.gameId),
    ["middle", "missing", "real"],
  );
});

test("title order distinguishes voiced and semi-voiced kana in both directions", () => {
  const titles = ["ぱ", "ば", "は", "が", "か"].map((title, index) => ({
    ...games[0],
    gameId: String(index),
    title,
  }));
  assert.deepEqual(
    sortGames(titles, "title_ascending", "ja", false).map((game) => game.title),
    ["か", "が", "は", "ば", "ぱ"],
  );
  assert.deepEqual(
    sortGames(titles, "title_ascending", "ja", true).map((game) => game.title),
    ["ぱ", "ば", "は", "が", "か"],
  );
});

test("sorts total playtime descending without mutating the source array", () => {
  const sorted = sortGames(games, "total_playtime_descending", "ja", false);
  assert.deepEqual(
    sorted.map((game) => game.gameId),
    ["more", "newer", "older", "never"],
  );
  assert.deepEqual(
    games.map((game) => game.gameId),
    ["never", "older", "newer", "more"],
  );
});

test("reverses each sort while keeping games without a last play time at the end", () => {
  assert.deepEqual(
    sortGames(games, "recently_registered", "ja", true).map((game) => game.gameId),
    ["more", "newer", "older", "never"],
  );
  assert.deepEqual(
    sortGames(games, "recently_played", "ja", true).map((game) => game.gameId),
    ["older", "newer", "never", "more"],
  );
  assert.deepEqual(
    sortGames(games, "total_playtime_descending", "ja", true).map((game) => game.gameId),
    ["never", "older", "newer", "more"],
  );
  assert.deepEqual(
    sortGames(games, "title_ascending", "ja", true).map((game) => game.gameId),
    ["more", "older", "newer", "never"],
  );
  assert.deepEqual(
    sortGames(games, "furigana", "ja", true).map((game) => game.gameId),
    ["older", "more", "never", "newer"],
  );
});
