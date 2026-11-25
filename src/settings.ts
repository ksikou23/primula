import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import type { PlaytimeSettings } from "./features/playtime/playtime";
import type { LanguagePreference } from "./i18n";
import type { ThemeMode } from "./theme";

export type ThumbnailSource = "fanza" | "booth" | "dlsite" | "steam" | "exe";
export type GameSort =
  | "recently_registered"
  | "recently_played"
  | "title_ascending"
  | "furigana"
  | "release_date_descending"
  | "total_playtime_descending";

type UiSettings = {
  language: LanguagePreference;
  theme: ThemeMode;
  accentColor: string;
  autoRefresh: boolean;
  erogamescapeOnRegistration: boolean;
  thumbnailPriority: ThumbnailSource[];
  gameSort: GameSort;
  gameSortReversed: boolean;
  prioritizeRunningGames: boolean;
  hiddenExecutables: string[];
};

export type BackgroundMuteSettings = {
  enabled: boolean;
  delaySeconds: number;
};

type SaveKey =
  | keyof UiSettings
  | "tray"
  | "playtime"
  | "gamePlaytimeMode"
  | "backgroundMute"
  | "gameBackgroundMute";
type SettingsSnapshot = {
  values: UiSettings;
  trayEnabled: boolean | null;
  playtime: PlaytimeSettings;
  backgroundMute: BackgroundMuteSettings;
  saving: Partial<Record<SaveKey, number>>;
};
type SaveNotice = { id: number; message: string };

let snapshot: SettingsSnapshot;
let notices: SaveNotice[] = [];
let nextNoticeId = 0;
const listeners = new Set<() => void>();
let pending: Promise<void> = Promise.resolve();

function notify() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export async function initializeSettings() {
  const [values, trayEnabled, playtime, backgroundMute] = await Promise.all([
    invoke<UiSettings>("get_ui_settings"),
    invoke<boolean>("get_tray_enabled"),
    invoke<PlaytimeSettings>("get_playtime_settings"),
    invoke<BackgroundMuteSettings>("get_background_mute_settings"),
  ]);
  snapshot = { values, trayEnabled, playtime, backgroundMute, saving: {} };
}

export function getUiSettings(): UiSettings {
  return snapshot.values;
}

export function isSettingSaving(key: SaveKey): boolean {
  return Boolean(snapshot.saving[key]);
}

export function useSettingsSnapshot(): SettingsSnapshot {
  return useSyncExternalStore(subscribe, () => snapshot);
}

export function useSettingsNotices(): SaveNotice[] {
  return useSyncExternalStore(subscribe, getSettingsNotices);
}

export function getSettingsNotices(): SaveNotice[] {
  return notices;
}

export function dismissSettingsNotice(id: number) {
  notices = notices.filter((notice) => notice.id !== id);
  notify();
}

export async function trackSettingsSave(
  key: SaveKey,
  operation: () => Promise<void>,
  message = "common.settingsSaveError",
): Promise<boolean> {
  snapshot = { ...snapshot, saving: { ...snapshot.saving, [key]: (snapshot.saving[key] ?? 0) + 1 } };
  notify();
  try {
    await operation();
    return true;
  } catch (error) {
    console.error("Failed to save settings:", error);
    if (!notices.some((notice) => notice.message === message)) {
      notices = [...notices, { id: ++nextNoticeId, message }];
      notify();
    }
    return false;
  } finally {
    snapshot = { ...snapshot, saving: { ...snapshot.saving, [key]: (snapshot.saving[key] ?? 1) - 1 } };
    notify();
  }
}

export async function refreshTrayEnabled(): Promise<boolean> {
  try {
    const trayEnabled = await invoke<boolean>("get_tray_enabled");
    snapshot = { ...snapshot, trayEnabled };
    notify();
    return true;
  } catch (error) {
    console.error("Failed to reload tray settings:", error);
    snapshot = { ...snapshot, trayEnabled: null };
    notify();
    return false;
  }
}

export function setTrayEnabled(enabled: boolean): Promise<boolean> {
  if (isSettingSaving("tray")) return Promise.resolve(false);
  return trackSettingsSave("tray", async () => {
    try {
      await invoke("set_tray_enabled", { enabled });
      snapshot = { ...snapshot, trayEnabled: enabled };
    } catch (error) {
      await refreshTrayEnabled();
      throw error;
    }
    notify();
  }, "settings.general.tray.saveError");
}

export function setPlaytimeSettings(playtime: PlaytimeSettings): Promise<boolean> {
  if (isSettingSaving("playtime")) return Promise.resolve(false);
  return trackSettingsSave("playtime", async () => {
    await invoke("set_playtime_settings", { settings: playtime });
    snapshot = { ...snapshot, playtime };
    notify();
  }, "playtime.saveSettingsError");
}

export function setBackgroundMuteSettings(backgroundMute: BackgroundMuteSettings): Promise<boolean> {
  if (isSettingSaving("backgroundMute")) return Promise.resolve(false);
  return trackSettingsSave("backgroundMute", async () => {
    await invoke("set_background_mute_settings", { settings: backgroundMute });
    snapshot = { ...snapshot, backgroundMute };
    notify();
  }, "settings.launch.backgroundMute.saveError");
}

export function updateUiSetting<K extends keyof UiSettings>(
  key: K,
  update: (current: UiSettings[K]) => UiSettings[K] | Promise<UiSettings[K]>,
  message?: string,
): Promise<boolean> {
  const operation = pending.then(async () => {
    const value = await update(snapshot.values[key]);
    await invoke("set_ui_setting", { setting: { key, value } });
    snapshot = {
      ...snapshot,
      values: {
        ...snapshot.values,
        [key]: value,
        ...(key === "gameSort" ? { gameSortReversed: false } : {}),
      },
    };
    notify();
  });
  pending = operation.then(() => undefined, () => undefined);
  return trackSettingsSave(key, () => operation, message);
}

export function setUiSetting<K extends keyof UiSettings>(
  key: K,
  value: UiSettings[K],
  message?: string,
): Promise<boolean> {
  return updateUiSetting(key, () => value, message);
}
