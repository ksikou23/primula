import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import type { LinkSiteKind } from "./features/games/linkSites";
import type { PlaytimeSettings } from "./features/playtime/playtime";
import type { LanguagePreference } from "./i18n";
import type { ThemeMode } from "./theme";

export type ThumbnailSource = "fanza" | "booth" | "dlsite" | "steam" | "vndb" | "exe";
export type GameSort =
  | "recently_registered"
  | "recently_played"
  | "title_ascending"
  | "furigana"
  | "release_date_descending"
  | "total_playtime_descending";
export type StartupBehavior = "showWindow" | "startInTray";
type WindowsStartupStatus = { available: boolean; enabled: boolean | null };

type UiSettings = {
  language: LanguagePreference;
  theme: ThemeMode;
  accentColor: string;
  autoRefresh: boolean;
  erogamescapeOnRegistration: boolean;
  /** The site the link dialog starts on, or `null` until one is chosen. */
  mainLinkSite: LinkSiteKind | null;
  thumbnailPriority: ThumbnailSource[];
  gameSort: GameSort;
  gameSortReversed: boolean;
  startupBehavior: StartupBehavior;
  prioritizeRunningGames: boolean;
  hiddenExecutables: string[];
  detectGames: boolean;
  /** Whether the window opens where it was and as large as it was when last used. */
  rememberWindow: boolean;
};

export type BackgroundMuteSettings = {
  enabled: boolean;
  delaySeconds: number;
  skipStreamingGames: boolean;
};

export type SandboxieSettings = {
  enabled: boolean;
  installDir: string | null;
  defaultBox: string;
  /** Remembers the volume of sandboxed games, which Windows forgets between launches. */
  keepVolume: boolean;
  /** Where boxes are moved to and retrieved from, such as a shared folder on a NAS. */
  archiveFolder?: string | null;
  /** Saves the box of every newly registered game from when it first ends, without asking. */
  snapshotNewGames?: boolean;
};

type SaveKey =
  | keyof UiSettings
  | "tray"
  | "windowsStartup"
  | "playtime"
  | "gamePlaytimeMode"
  | "backgroundMute"
  | "gameBackgroundMute"
  | "sandboxie"
  | "gameSandboxie";
type SettingsSnapshot = {
  values: UiSettings;
  trayEnabled: boolean | null;
  windowsStartup: WindowsStartupStatus;
  playtime: PlaytimeSettings;
  backgroundMute: BackgroundMuteSettings;
  sandboxie: SandboxieSettings | null;
  saving: Partial<Record<SaveKey, number>>;
};
type SaveNotice = { id: number; message: string };

let snapshot: SettingsSnapshot;
let notices: SaveNotice[] = [];
let nextNoticeId = 0;
const listeners = new Set<() => void>();
let pending: Promise<void> = Promise.resolve();
let sandboxieLoad: Promise<boolean> | null = null;

function notify() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export async function initializeSettings() {
  const [values, trayEnabled, playtime, backgroundMute, windowsStartup, sandboxie] = await Promise.all([
    invoke<UiSettings>("get_ui_settings"),
    invoke<boolean>("get_tray_enabled"),
    invoke<PlaytimeSettings>("get_playtime_settings"),
    invoke<BackgroundMuteSettings>("get_background_mute_settings"),
    invoke<WindowsStartupStatus>("get_windows_startup_status").catch((error: unknown) => {
      console.error("Failed to load Windows startup settings:", error);
      return { available: true, enabled: null };
    }),
    invoke<SandboxieSettings>("get_sandboxie_settings").catch((error: unknown) => {
      console.error("Failed to load Sandboxie settings:", error);
      return null;
    }),
  ]);
  snapshot = { values, trayEnabled, windowsStartup, playtime, backgroundMute, sandboxie, saving: {} };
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
  return trackSettingsSave(
    "tray",
    async () => {
      try {
        await invoke("set_tray_enabled", { enabled });
        snapshot = { ...snapshot, trayEnabled: enabled };
      } catch (error) {
        await refreshTrayEnabled();
        throw error;
      }
      notify();
    },
    "settings.general.tray.saveError",
  );
}

export async function refreshWindowsStartup(): Promise<boolean> {
  try {
    const windowsStartup = await invoke<WindowsStartupStatus>("get_windows_startup_status");
    snapshot = { ...snapshot, windowsStartup };
    notify();
    return true;
  } catch (error) {
    console.error("Failed to reload Windows startup settings:", error);
    snapshot = {
      ...snapshot,
      windowsStartup: { ...snapshot.windowsStartup, enabled: null },
    };
    notify();
    return false;
  }
}

export function setWindowsStartupEnabled(enabled: boolean): Promise<boolean> {
  if (isSettingSaving("windowsStartup")) return Promise.resolve(false);
  return trackSettingsSave(
    "windowsStartup",
    async () => {
      try {
        await invoke("set_windows_startup_enabled", { enabled });
        snapshot = {
          ...snapshot,
          windowsStartup: { ...snapshot.windowsStartup, enabled },
        };
      } catch (error) {
        await refreshWindowsStartup();
        throw error;
      }
      notify();
    },
    "settings.general.tray.startupSaveError",
  );
}

export function setPlaytimeSettings(playtime: PlaytimeSettings): Promise<boolean> {
  if (isSettingSaving("playtime")) return Promise.resolve(false);
  return trackSettingsSave(
    "playtime",
    async () => {
      await invoke("set_playtime_settings", { settings: playtime });
      snapshot = { ...snapshot, playtime };
      notify();
    },
    "playtime.saveSettingsError",
  );
}

export function setBackgroundMuteSettings(backgroundMute: BackgroundMuteSettings): Promise<boolean> {
  if (isSettingSaving("backgroundMute")) return Promise.resolve(false);
  return trackSettingsSave(
    "backgroundMute",
    async () => {
      await invoke("set_background_mute_settings", { settings: backgroundMute });
      snapshot = { ...snapshot, backgroundMute };
      notify();
    },
    "settings.launch.backgroundMute.saveError",
  );
}

export function refreshSandboxieSettings(): Promise<boolean> {
  if (sandboxieLoad) return sandboxieLoad;
  sandboxieLoad = (async () => {
    try {
      const sandboxie = await invoke<SandboxieSettings>("get_sandboxie_settings");
      snapshot = { ...snapshot, sandboxie };
      notify();
      return true;
    } catch (error) {
      console.error("Failed to load Sandboxie settings:", error);
      return false;
    } finally {
      sandboxieLoad = null;
    }
  })();
  return sandboxieLoad;
}

export function setSandboxieSettings(sandboxie: SandboxieSettings): Promise<boolean> {
  if (isSettingSaving("sandboxie")) return Promise.resolve(false);
  return trackSettingsSave(
    "sandboxie",
    async () => {
      await invoke("set_sandboxie_settings", { settings: sandboxie });
      snapshot = { ...snapshot, sandboxie };
      notify();
    },
    "settings.launch.sandboxie.saveError",
  );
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
  pending = operation.then(
    () => undefined,
    () => undefined,
  );
  return trackSettingsSave(key, () => operation, message);
}

export function setUiSetting<K extends keyof UiSettings>(
  key: K,
  value: UiSettings[K],
  message?: string,
): Promise<boolean> {
  return updateUiSetting(key, () => value, message);
}
