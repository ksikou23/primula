import { getUiSettings, setUiSetting } from "./settings";

export type ThemeMode = "auto" | "light" | "dark";

let systemThemeQuery: MediaQueryList | undefined;

function getSystemThemeQuery(): MediaQueryList {
  if (!systemThemeQuery) {
    systemThemeQuery = window.matchMedia("(prefers-color-scheme: dark)");
  }

  return systemThemeQuery;
}

export function getThemeMode(): ThemeMode {
  return getUiSettings().theme;
}

function isHexColor(value: string | null): value is string {
  return value !== null && /^#[\da-f]{6}$/i.test(value);
}

export function getAccentColor(): string {
  return getUiSettings().accentColor;
}

function getAccentForeground(color: string): string {
  const channels = color.slice(1).match(/.{2}/g);
  if (!channels) {
    throw new TypeError("Accent color must be a six-digit hex color.");
  }

  const luminance = channels
    .map((channel) => parseInt(channel, 16) / 255)
    .map((value) =>
      value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
    )
    .reduce((sum, value, index) => {
      const weights = [0.2126, 0.7152, 0.0722];
      return sum + value * weights[index];
    }, 0);

  const blackContrast = (luminance + 0.05) / 0.05;
  const whiteContrast = 1.05 / (luminance + 0.05);

  return blackContrast >= whiteContrast ? "#000000" : "#ffffff";
}

function applyAccentColor(color: string) {
  const root = document.documentElement;
  root.style.setProperty("--primula-accent-color", color);
  root.style.setProperty(
    "--primula-accent-foreground",
    getAccentForeground(color)
  );
}

export async function setAccentColor(color: string) {
  if (!isHexColor(color)) {
    throw new TypeError("Accent color must be a six-digit hex color.");
  }

  if (await setUiSetting("accentColor", color)) {
    applyAccentColor(color);
  }
}

function applyThemeMode(mode: ThemeMode) {
  const root = document.documentElement;
  const isDark =
    mode === "dark" || (mode === "auto" && getSystemThemeQuery().matches);

  root.classList.toggle("light", mode === "light");
  root.classList.toggle("dark", isDark);
}

function handleSystemThemeChange() {
  if (getThemeMode() === "auto") {
    applyThemeMode("auto");
  }
}

export async function setThemeMode(mode: ThemeMode) {
  if (await setUiSetting("theme", mode)) {
    applyThemeMode(mode);
  }
}

export function initializeTheme() {
  applyThemeMode(getThemeMode());
  getSystemThemeQuery().addEventListener("change", handleSystemThemeChange);
  applyAccentColor(getAccentColor());
}
