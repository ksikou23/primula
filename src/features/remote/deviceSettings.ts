import type { Position } from "./remoteInput";

export type AutoDisplay = "none" | "expanded" | "fullscreen";
// Where black-bar input goes in a game without a saved point.
export type BlackBarTarget = "center" | "nearest";
// A black-bar point saved for one game, with the title it had when saved so the list can name it.
export type BlackBarPoint = Position & { title: string | null };
export type RemoteSettings = {
  blackBarClick: boolean;
  blackBarTarget: BlackBarTarget;
  blackBarPoints: Record<string, BlackBarPoint>;
  mouseHover: boolean;
  reverseWheel: boolean;
  reverseSwipe: boolean;
  hideUnavailableButtons: boolean;
  autoDisplay: AutoDisplay;
  threeFingerDisplay: AutoDisplay;
  middleHoldDisplay: AutoDisplay;
};
export type DisplaySettingKey = "autoDisplay" | "threeFingerDisplay" | "middleHoldDisplay";

const SETTINGS_STORAGE_KEY = "primula.remote.settings";
export const AUTO_DISPLAYS: readonly AutoDisplay[] = ["none", "expanded", "fullscreen"];
export const BLACK_BAR_TARGETS: readonly BlackBarTarget[] = ["center", "nearest"];
export const DEFAULT_SETTINGS: RemoteSettings = {
  blackBarClick: true,
  blackBarTarget: "center",
  blackBarPoints: {},
  mouseHover: true,
  reverseWheel: false,
  reverseSwipe: false,
  hideUnavailableButtons: false,
  autoDisplay: "none",
  threeFingerDisplay: "none",
  middleHoldDisplay: "none",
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
      const flag = (key: Exclude<keyof RemoteSettings, DisplaySettingKey | "blackBarTarget" | "blackBarPoints">) =>
        typeof stored[key] === "boolean" ? stored[key] : DEFAULT_SETTINGS[key];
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
        hideUnavailableButtons: flag("hideUnavailableButtons"),
        autoDisplay: display("autoDisplay"),
        threeFingerDisplay: display("threeFingerDisplay"),
        middleHoldDisplay: display("middleHoldDisplay"),
      };
    }
  } catch (reason) {
    console.error("Failed to read remote settings:", reason);
  }
  return DEFAULT_SETTINGS;
}

export function saveSettings(settings: RemoteSettings) {
  try {
    localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch (reason) {
    console.error("Failed to save remote settings:", reason);
  }
}
