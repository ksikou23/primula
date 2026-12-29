import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { LanguagePreference } from "../../i18n";
import type { Position } from "./remoteInput";

export type AutoDisplay = "none" | "expanded" | "fullscreen";
// Where black-bar input goes in a game without a saved point.
export type BlackBarTarget = "center" | "nearest";
// A black-bar point saved for one game, with the title it had when saved so the list can name it.
export type BlackBarPoint = Position & { title: string | null };
// The limits of a stream this browser starts; the saver keeps data use down on metered connections.
export type StreamQuality = "standard" | "saver";
// Where the clock and playtime go while the stream is expanded or fullscreen: only where a black bar has room, or over
// the game when none does.
export type ExpandedInfoMode = "none" | "overlay" | "blackBar";
// Where they go while the stream is part of the page: above the video, or on it as with the overlay above.
export type NormalInfoMode = "none" | "outside" | "overlay";
// The playtime of the streamed game to show.
export type InfoPlaytime = "none" | "session" | "total";
export type ThemePreference = "system" | "light" | "dark";
export type RemoteSettings = {
  blackBarClick: boolean;
  blackBarTarget: BlackBarTarget;
  blackBarPoints: Record<string, BlackBarPoint>;
  mouseHover: boolean;
  reverseWheel: boolean;
  reverseSwipe: boolean;
  /** Scrolls the page by a fixed distance for each wheel event, the way the stream sends them to the PC. */
  fixedWheelScroll: boolean;
  hideUnavailableButtons: boolean;
  /** Plays the stream with its audio at once, unless the browser blocks it, instead of offering the audio. */
  autoEnableAudio: boolean;
  /** Plays the stream's audio along with other apps' audio, so neither stops the other. */
  mixAudio: boolean;
  /** How loud the stream's audio is, as a percentage of the game's, while this browser has control. */
  streamVolume: number;
  autoDisplay: AutoDisplay;
  threeFingerDisplay: AutoDisplay;
  middleHoldDisplay: AutoDisplay;
  showClock: boolean;
  infoPlaytime: InfoPlaytime;
  expandedInfo: ExpandedInfoMode;
  normalInfo: NormalInfoMode;
  /** The size of the clock and playtime on the video, as a percentage of its normal size. */
  infoSize: number;
  streamQuality: StreamQuality;
  language: LanguagePreference;
  theme: ThemePreference;
};
export type DisplaySettingKey = "autoDisplay" | "threeFingerDisplay" | "middleHoldDisplay";

const SETTINGS_STORAGE_KEY = "primula.remote.settings";
export const AUTO_DISPLAYS: readonly AutoDisplay[] = ["none", "expanded", "fullscreen"];
export const BLACK_BAR_TARGETS: readonly BlackBarTarget[] = ["center", "nearest"];
export const EXPANDED_INFO_MODES: readonly ExpandedInfoMode[] = ["none", "overlay", "blackBar"];
export const NORMAL_INFO_MODES: readonly NormalInfoMode[] = ["none", "outside", "overlay"];
export const INFO_PLAYTIMES: readonly InfoPlaytime[] = ["none", "session", "total"];
export const STREAM_QUALITIES: readonly StreamQuality[] = ["standard", "saver"];
export const LANGUAGES: readonly LanguagePreference[] = ["system", "en", "ja"];
export const THEMES: readonly ThemePreference[] = ["system", "light", "dark"];
export const MAX_STREAM_VOLUME = 300;
export const MIN_INFO_SIZE = 50;
export const MAX_INFO_SIZE = 300;
export const DEFAULT_SETTINGS: RemoteSettings = {
  blackBarClick: true,
  blackBarTarget: "center",
  blackBarPoints: {},
  mouseHover: true,
  reverseWheel: false,
  reverseSwipe: false,
  fixedWheelScroll: false,
  hideUnavailableButtons: false,
  autoEnableAudio: false,
  mixAudio: false,
  streamVolume: 100,
  autoDisplay: "none",
  threeFingerDisplay: "none",
  middleHoldDisplay: "none",
  showClock: true,
  infoPlaytime: "none",
  expandedInfo: "none",
  normalInfo: "none",
  infoSize: 100,
  streamQuality: "standard",
  language: "system",
  theme: "system",
};
export const DISPLAY_SETTINGS: readonly DisplaySettingKey[] = [
  "autoDisplay",
  "threeFingerDisplay",
  "middleHoldDisplay",
];

function storedPoints(value: unknown): Record<string, BlackBarPoint> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(
    Object.entries(value).flatMap(([gameId, point]): [string, BlackBarPoint][] => {
      if (!point || typeof point !== "object") return [];
      const { x, y, title } = point as Record<string, unknown>;
      return typeof x === "number" &&
        typeof y === "number" &&
        x >= 0 &&
        x <= 1 &&
        y >= 0 &&
        y <= 1 &&
        (title === null || typeof title === "string")
        ? [[gameId, { x, y, title }]]
        : [];
    }),
  );
}

export function loadSettings(): RemoteSettings {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(SETTINGS_STORAGE_KEY) ?? "null");
    if (value && typeof value === "object") {
      const stored = value as Record<string, unknown>;
      const flag = (
        key: Exclude<
          keyof RemoteSettings,
          | DisplaySettingKey
          | "blackBarTarget"
          | "blackBarPoints"
          | "streamVolume"
          | "expandedInfo"
          | "normalInfo"
          | "infoPlaytime"
          | "infoSize"
          | "streamQuality"
          | "language"
          | "theme"
        >,
      ) => (typeof stored[key] === "boolean" ? stored[key] : DEFAULT_SETTINGS[key]);
      const display = (key: DisplaySettingKey) =>
        AUTO_DISPLAYS.includes(stored[key] as AutoDisplay) ? (stored[key] as AutoDisplay) : DEFAULT_SETTINGS[key];
      return {
        blackBarClick: flag("blackBarClick"),
        blackBarTarget: BLACK_BAR_TARGETS.includes(stored.blackBarTarget as BlackBarTarget)
          ? (stored.blackBarTarget as BlackBarTarget)
          : DEFAULT_SETTINGS.blackBarTarget,
        blackBarPoints: storedPoints(stored.blackBarPoints),
        mouseHover: flag("mouseHover"),
        reverseWheel: flag("reverseWheel"),
        reverseSwipe: flag("reverseSwipe"),
        fixedWheelScroll: flag("fixedWheelScroll"),
        hideUnavailableButtons: flag("hideUnavailableButtons"),
        autoEnableAudio: flag("autoEnableAudio"),
        mixAudio: flag("mixAudio"),
        streamVolume:
          Number.isInteger(stored.streamVolume) &&
          (stored.streamVolume as number) >= 0 &&
          (stored.streamVolume as number) <= MAX_STREAM_VOLUME
            ? (stored.streamVolume as number)
            : DEFAULT_SETTINGS.streamVolume,
        autoDisplay: display("autoDisplay"),
        threeFingerDisplay: display("threeFingerDisplay"),
        middleHoldDisplay: display("middleHoldDisplay"),
        showClock: flag("showClock"),
        expandedInfo: EXPANDED_INFO_MODES.includes(stored.expandedInfo as ExpandedInfoMode)
          ? (stored.expandedInfo as ExpandedInfoMode)
          : DEFAULT_SETTINGS.expandedInfo,
        normalInfo: NORMAL_INFO_MODES.includes(stored.normalInfo as NormalInfoMode)
          ? (stored.normalInfo as NormalInfoMode)
          : DEFAULT_SETTINGS.normalInfo,
        infoPlaytime: INFO_PLAYTIMES.includes(stored.infoPlaytime as InfoPlaytime)
          ? (stored.infoPlaytime as InfoPlaytime)
          : DEFAULT_SETTINGS.infoPlaytime,
        infoSize:
          Number.isInteger(stored.infoSize) &&
          (stored.infoSize as number) >= MIN_INFO_SIZE &&
          (stored.infoSize as number) <= MAX_INFO_SIZE
            ? (stored.infoSize as number)
            : DEFAULT_SETTINGS.infoSize,
        streamQuality: STREAM_QUALITIES.includes(stored.streamQuality as StreamQuality)
          ? (stored.streamQuality as StreamQuality)
          : DEFAULT_SETTINGS.streamQuality,
        language: LANGUAGES.includes(stored.language as LanguagePreference)
          ? (stored.language as LanguagePreference)
          : DEFAULT_SETTINGS.language,
        theme: THEMES.includes(stored.theme as ThemePreference)
          ? (stored.theme as ThemePreference)
          : DEFAULT_SETTINGS.theme,
      };
    }
  } catch (reason) {
    console.error("Failed to read remote settings:", reason);
  }
  return DEFAULT_SETTINGS;
}

function saveSettings(settings: RemoteSettings) {
  try {
    localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch (reason) {
    console.error("Failed to save remote settings:", reason);
  }
}

/** The language to show, which follows this browser's languages unless one was chosen. */
export function resolveLanguage(preference: LanguagePreference): "en" | "ja" {
  if (preference !== "system") return preference;
  return (navigator.languages.length ? navigator.languages : [navigator.language])
    .map((value) => value.toLowerCase())
    .find((value) => value.startsWith("ja") || value.startsWith("en"))
    ?.startsWith("ja")
    ? "ja"
    : "en";
}

const THEME_COLORS = { light: "#f5f6f8", dark: "#111318" } as const;

/**
 * Shows the page in the chosen colors, following this browser's light or dark setting unless one was chosen.
 * Returns a function that stops following the browser.
 */
export function applyTheme(preference: ThemePreference): () => void {
  const query = preference === "system" ? window.matchMedia?.("(prefers-color-scheme: light)") : undefined;
  const apply = () => {
    const theme = preference === "system" ? (query?.matches ? "light" : "dark") : preference;
    document.documentElement.dataset.theme = theme;
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", THEME_COLORS[theme]);
  };
  apply();
  query?.addEventListener("change", apply);
  return () => query?.removeEventListener("change", apply);
}

export function isDefaultSettings(settings: RemoteSettings): boolean {
  return (Object.keys(DEFAULT_SETTINGS) as (keyof RemoteSettings)[]).every((key) =>
    key === "blackBarPoints"
      ? Object.keys(settings.blackBarPoints).length === 0
      : settings[key] === DEFAULT_SETTINGS[key],
  );
}

export type SettingsChange = Partial<RemoteSettings> | ((current: RemoteSettings) => Partial<RemoteSettings>);

/**
 * The settings kept in this browser, saved whenever they change. A display this browser cannot use
 * starts as the expanded view instead.
 */
export function useDeviceSettings(canFullscreen: boolean): [RemoteSettings, (change: SettingsChange) => void] {
  const [settings, setSettings] = useState(() => {
    const loaded = loadSettings();
    const supported = (mode: AutoDisplay) => (mode === "fullscreen" && !canFullscreen ? "expanded" : mode);
    return {
      ...loaded,
      autoDisplay: supported(loaded.autoDisplay),
      threeFingerDisplay: supported(loaded.threeFingerDisplay),
      middleHoldDisplay: supported(loaded.middleHoldDisplay),
    };
  });
  // Applied before the page is painted, so it does not flash in the other colors.
  useLayoutEffect(() => applyTheme(settings.theme), [settings.theme]);
  const shownLanguage = useRef(resolveLanguage(settings.language));
  useEffect(() => {
    saveSettings(settings);
    // Titles and messages already on the screen are in the old language, so the page starts again in the new one.
    if (resolveLanguage(settings.language) !== shownLanguage.current) window.location.reload();
  }, [settings]);
  const update = useCallback((change: SettingsChange) => {
    setSettings((current) => {
      const values = typeof change === "function" ? change(current) : change;
      const keys = Object.keys(values) as (keyof RemoteSettings)[];
      // Keep the same object when nothing changes, so nothing renders or saves again.
      return keys.every((key) => values[key] === current[key]) ? current : { ...current, ...values };
    });
  }, []);
  return [settings, update];
}
