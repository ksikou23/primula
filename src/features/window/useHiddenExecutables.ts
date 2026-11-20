import { useState } from "react";

type HiddenExecutableSettings = {
  names: string[];
  loadFailed: boolean;
};

type SettingsError = "load" | "save" | null;

const hiddenExecutableStorageKey = "primula-hidden-executables";
const defaultHiddenExecutables = [
  "primula.exe",
  "explorer.exe",
  "taskmgr.exe",
  "systemsettings.exe",
  "windowsterminal.exe",
  "notepad.exe",
  "msedge.exe",
  "chrome.exe",
  "brave.exe",
  "firefox.exe",
  "winword.exe",
  "excel.exe",
  "powerpnt.exe",
  "outlook.exe",
  "onenote.exe",
  "msaccess.exe",
  "mspub.exe",
];

function normalizeExecutableName(exeName: string) {
  return exeName.trim().toLowerCase();
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function readHiddenExecutableSettings(): HiddenExecutableSettings {
  try {
    const storedSettings = window.localStorage.getItem(
      hiddenExecutableStorageKey
    );
    if (storedSettings === null) {
      return { names: [...defaultHiddenExecutables], loadFailed: false };
    }

    const parsedSettings: unknown = JSON.parse(storedSettings);
    if (!isStringArray(parsedSettings)) {
      throw new Error("Stored hidden executable settings are invalid.");
    }

    const uniqueNames = new Map<string, string>();
    for (const exeName of parsedSettings) {
      const trimmedName = exeName.trim();
      const normalizedName = normalizeExecutableName(trimmedName);
      if (normalizedName && !uniqueNames.has(normalizedName)) {
        uniqueNames.set(normalizedName, trimmedName);
      }
    }

    return { names: [...uniqueNames.values()], loadFailed: false };
  } catch (error) {
    console.error("Failed to load hidden executable settings:", error);
    return { names: [], loadFailed: true };
  }
}

export function useHiddenExecutables() {
  const [hiddenSettings, setHiddenSettings] = useState(
    readHiddenExecutableSettings
  );
  const [settingsError, setSettingsError] = useState<SettingsError>(
    hiddenSettings.loadFailed ? "load" : null
  );

  function getHiddenExecutableIndex(exeName: string) {
    const normalizedName = normalizeExecutableName(exeName);
    return hiddenSettings.names.findIndex(
      (hiddenName) => normalizeExecutableName(hiddenName) === normalizedName
    );
  }

  function isExecutableHidden(exeName: string) {
    return getHiddenExecutableIndex(exeName) !== -1;
  }

  function saveHiddenExecutables(names: string[]) {
    try {
      window.localStorage.setItem(
        hiddenExecutableStorageKey,
        JSON.stringify(names)
      );
    } catch (error) {
      console.error("Failed to save hidden executable settings:", error);
      setSettingsError("save");
      return false;
    }

    setHiddenSettings({ names, loadFailed: false });
    setSettingsError(null);
    return true;
  }

  function hideExecutable(exeName: string) {
    if (hiddenSettings.loadFailed) {
      setSettingsError("load");
      return false;
    }
    if (isExecutableHidden(exeName)) {
      return false;
    }

    return saveHiddenExecutables([
      ...hiddenSettings.names,
      exeName.trim(),
    ]);
  }

  function showExecutable(exeName: string) {
    saveHiddenExecutables(
      hiddenSettings.names.filter(
        (hiddenName) =>
          normalizeExecutableName(hiddenName) !==
          normalizeExecutableName(exeName)
      )
    );
  }

  function resetHiddenExecutables() {
    saveHiddenExecutables([...defaultHiddenExecutables]);
  }

  return {
    hiddenSettings,
    settingsError,
    getHiddenExecutableIndex,
    isExecutableHidden,
    hideExecutable,
    showExecutable,
    resetHiddenExecutables,
  };
}
