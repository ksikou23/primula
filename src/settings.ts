import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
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

type SaveKey =
  | keyof UiSettings
  | "tray"
  | "playtime"
  | "gamePlaytimeMode"
  | "backgroundMute"
  | "gameBackgroundMute";
type SettingsSnapshot = {
  values: UiSettings;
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
  snapshot = { values: await invoke<UiSettings>("get_ui_settings"), saving: {} };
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
