import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import i18next from "i18next";
import { formatPlaytime, type PlaytimeSettings } from "../src/features/playtime/playtime.ts";

const ja = JSON.parse(await readFile(new URL("../src/i18n/locales/ja.json", import.meta.url), "utf8"));
const en = JSON.parse(await readFile(new URL("../src/i18n/locales/en.json", import.meta.url), "utf8"));
const i18n = i18next.createInstance();
await i18n.init({
  resources: { ja: { translation: ja }, en: { translation: en } },
  lng: "ja",
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

const settings: PlaytimeSettings = {
  activeOnly: false,
  individualEnabled: false,
  displayDays: false,
  displayFormat: "language",
};

test("follows the UI language or uses the explicitly selected language", () => {
  const jaT = i18n.getFixedT("ja");
  const enT = i18n.getFixedT("en");
  assert.equal(formatPlaytime(300, settings, jaT), "5分");
  assert.equal(formatPlaytime(300, settings, enT), "5min");
  assert.equal(formatPlaytime(45240, { ...settings, displayFormat: "english" }, jaT), "12h 34min");
  assert.equal(formatPlaytime(43500, { ...settings, displayFormat: "english" }, jaT), "12h 05min");
  assert.equal(formatPlaytime(45240, { ...settings, displayFormat: "japanese" }, enT), "12時間 34分");
});

test("formats colon notation and rounded hour boundaries", () => {
  const colon = { ...settings, displayFormat: "colon" } as const;
  const t = i18n.getFixedT("ja");
  assert.equal(formatPlaytime(300, colon, t), "0:05");
  assert.equal(formatPlaytime(3569, colon, t), "0:59");
  assert.equal(formatPlaytime(3570, colon, t), "1:00");
  assert.equal(formatPlaytime(45240, colon, t), "12:34");
  assert.equal(formatPlaytime(92040, colon, t), "25:34");
});

test("shows days in each format when enabled", () => {
  const days = { ...settings, displayDays: true };
  assert.equal(formatPlaytime(92040, { ...days, displayFormat: "japanese" }, i18n.getFixedT("en")), "1日 1時間 34分");
  assert.equal(formatPlaytime(92040, { ...days, displayFormat: "english" }, i18n.getFixedT("ja")), "1d 1h 34min");
  assert.equal(formatPlaytime(92040, { ...days, displayFormat: "colon" }, i18n.getFixedT("ja")), "1日 01:34");
  assert.equal(formatPlaytime(92040, { ...days, displayFormat: "colon" }, i18n.getFixedT("en")), "1d 01:34");
});
