import { afterEach, describe, expect, it, vi } from "vitest";
import type { Game, GameData } from "../../src/gameData";
import type { Brand } from "../../src/features/brands/brands";
import { buildSearchIndex, searchIndex, type JapaneseReading } from "../../src/features/search/searchIndex";

const readings: Record<string, string> = {
  写真: "しゃしん",
  別名: "べつめい",
  東京: "とうきょう",
  近道: "ちかみち",
};

const romaji: Record<string, Partial<Record<"hepburn" | "nippon", string>>> = {
  しゃしん: { hepburn: "shashin", nippon: "syasin" },
  べつめい: { hepburn: "betsumei", nippon: "betsumei" },
  とうきょう: { hepburn: "toukyou", nippon: "toukyou" },
  ちかみち: { hepburn: "chikamichi", nippon: "tikamiti" },
};

const reading: JapaneseReading = {
  async toHiragana(value) {
    return readings[value] ?? (/^[\u3040-\u30ff]+$/u.test(value) ? value : null);
  },
  async toRomaji(value, system) {
    return romaji[value]?.[system] ?? null;
  },
};

function game(gameId: string, title: string | null, furigana: string | null = null, vndbAliases: string[] = []): Game {
  return {
    gameId,
    title,
    executablePath: `${gameId}.exe`,
    linkedId: null,
    furigana,
    vndbAliases,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 0,
  };
}

function brand(id: string, name: string | null, furigana: string | null = null): Brand {
  return { kind: "local", id, name, furigana };
}

function data(games: Game[], brands: Brand[] = []): Pick<GameData, "games" | "brands"> {
  return { games, brands: { brands, games: [] } };
}

afterEach(() => vi.restoreAllMocks());

describe("search index", () => {
  it("matches titles, source readings, VNDB aliases, and both romanization systems", async () => {
    const result = await buildSearchIndex(
      data([game("photo", "写真", "しゃしん", ["別名"])], [brand("studio", "写真", "しゃしん")]),
      reading,
    );

    expect(searchIndex(result.candidates, "写真", "ja").map(({ kind, id }) => [kind, id])).toEqual([
      ["brand", "local:studio"],
      ["game", "photo"],
    ]);
    expect(searchIndex(result.candidates, "しゃしん", "ja")).toHaveLength(2);
    expect(searchIndex(result.candidates, "shashin", "ja")).toHaveLength(2);
    expect(searchIndex(result.candidates, "syasin", "ja")).toHaveLength(2);
    expect(searchIndex(result.candidates, "別名", "ja").map((candidate) => candidate.id)).toEqual(["photo"]);
    expect(searchIndex(result.candidates, "betsumei", "ja").map((candidate) => candidate.id)).toEqual(["photo"]);
  });

  it("generates a fallback reading and does not generate long-vowel omissions", async () => {
    const result = await buildSearchIndex(data([game("tokyo", "東京")]), reading);

    expect(searchIndex(result.candidates, "toukyou", "ja").map((candidate) => candidate.id)).toEqual(["tokyo"]);
    expect(searchIndex(result.candidates, "tokyo", "ja")).toEqual([]);
    expect(result.readingError).toBe(false);
  });

  it("prioritizes direct title, reading, and alias matches ahead of romanized matches", async () => {
    const result = await buildSearchIndex(
      data([
        game("romanized", "A", "ちかみち"),
        game("alias", "B", null, ["chikamichi"]),
        game("reading", "C", "chikamichi"),
        game("title", "chikamichi"),
      ]),
      reading,
    );

    expect(searchIndex(result.candidates, "chikamichi", "en").map((candidate) => candidate.id)).toEqual([
      "title",
      "reading",
      "alias",
      "romanized",
    ]);
  });

  it("finds titles however their spaces, symbols and kana are typed", async () => {
    const result = await buildSearchIndex(
      data([game("symbols", "ゲーム・A ～Second Season～"), game("reading", "写真"), game("star", "★")]),
      reading,
    );
    const found = (query: string) => searchIndex(result.candidates, query, "ja").map((candidate) => candidate.id);

    for (const query of ["ゲームA", "げーむa", "ゲーム A", "ゲーム-A", "A second", "secondseason"])
      expect(found(query)).toEqual(["symbols"]);
    expect(found("シャシン")).toEqual(["reading"]);
    expect(found("★")).toEqual(["star"]);
    expect(found("☆")).toEqual([]);
    expect(found("  ")).toEqual([]);
  });

  it("finds games with every word, in any order and in different names", async () => {
    const result = await buildSearchIndex(
      data([game("both", "東京 写真", "とうきょう しゃしん", ["Alias"]), game("one", "東京")]),
      reading,
    );
    const found = (query: string) => searchIndex(result.candidates, query, "ja").map((candidate) => candidate.id);

    expect(found("写真 東京")).toEqual(["both"]);
    expect(found("しゃしん alias")).toEqual(["both"]);
    expect(found("東京 missing")).toEqual([]);
    expect(found("東京")).toEqual(["one", "both"]);
  });

  it("puts names that start with the query first among equally good matches", async () => {
    const result = await buildSearchIndex(data([game("inside", "A Story"), game("start", "Story B")]), reading);

    expect(searchIndex(result.candidates, "story", "en").map((candidate) => candidate.id)).toEqual(["start", "inside"]);
  });

  it("caps results at ten and keeps each game or brand unique", async () => {
    const games = Array.from({ length: 12 }, (_, index) =>
      game(`game-${index}`, `Search ${index}`, "search", ["search alias"]),
    );
    const result = await buildSearchIndex(data(games), reading);

    const found = searchIndex(result.candidates, "search", "en");
    expect(found).toHaveLength(10);
    expect(new Set(found.map((candidate) => `${candidate.kind}:${candidate.id}`)).size).toBe(10);
    expect(searchIndex(result.candidates, "search", "en", Number.POSITIVE_INFINITY)).toHaveLength(12);
  });

  it("retains direct matches and reports failed reading generation", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const result = await buildSearchIndex(data([game("game", "写真")]), {
      async toHiragana() {
        throw new Error("analyzer unavailable");
      },
      async toRomaji() {
        return null;
      },
    });

    expect(result.readingError).toBe(true);
    expect(searchIndex(result.candidates, "写真", "ja").map((candidate) => candidate.id)).toEqual(["game"]);
    expect(console.error).toHaveBeenCalledOnce();
  });
});
