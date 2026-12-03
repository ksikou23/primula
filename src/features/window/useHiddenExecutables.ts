import { invoke } from "@tauri-apps/api/core";
import { updateUiSetting, useSettingsSnapshot } from "@/settings";

function normalizeExecutableName(exeName: string) {
  return exeName.trim().toLowerCase();
}

export function useHiddenExecutables() {
  const { values, saving } = useSettingsSnapshot();
  const names = values.hiddenExecutables;

  function getHiddenExecutableIndex(exeName: string) {
    const normalizedName = normalizeExecutableName(exeName);
    return names.findIndex((hiddenName) => normalizeExecutableName(hiddenName) === normalizedName);
  }

  function isExecutableHidden(exeName: string) {
    return getHiddenExecutableIndex(exeName) !== -1;
  }

  async function hideExecutable(exeName: string) {
    if (isExecutableHidden(exeName)) return false;
    return updateUiSetting(
      "hiddenExecutables",
      (current) => {
        const normalized = normalizeExecutableName(exeName);
        return current.some((name) => normalizeExecutableName(name) === normalized)
          ? current
          : [...current, exeName.trim()];
      },
      "home.saveHiddenExecutablesError",
    );
  }

  async function showExecutable(exeName: string) {
    return updateUiSetting(
      "hiddenExecutables",
      (current) => current.filter((name) => normalizeExecutableName(name) !== normalizeExecutableName(exeName)),
      "home.saveHiddenExecutablesError",
    );
  }

  async function resetHiddenExecutables() {
    return updateUiSetting(
      "hiddenExecutables",
      () => invoke<string[]>("get_default_hidden_executables"),
      "home.saveHiddenExecutablesError",
    );
  }

  return {
    hiddenExecutables: names,
    saving: Boolean(saving.hiddenExecutables),
    getHiddenExecutableIndex,
    isExecutableHidden,
    hideExecutable,
    showExecutable,
    resetHiddenExecutables,
  };
}
