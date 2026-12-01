import { describe, expect, it } from "vitest";
import { japaneseReading } from "../../src/features/search/japaneseReading";

describe("Japanese reading conversion", () => {
  it("converts kana to Hiragana and both supported romanizations without analyzer initialization", async () => {
    await expect(japaneseReading.toHiragana("シャシン")).resolves.toBe("しゃしん");
    await expect(japaneseReading.toRomaji("しゃしん", "hepburn")).resolves.toBe("shashin");
    await expect(japaneseReading.toRomaji("しゃしん", "nippon")).resolves.toBe("syasin");
  });
});
