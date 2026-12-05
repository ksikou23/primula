import assert from "node:assert/strict";
import test from "node:test";
import {
  dismissSettingsNotice,
  getSettingsNotices,
  getUiSettings,
  initializeSettings,
  isSettingSaving,
  setUiSetting,
  updateUiSetting,
} from "../src/settings.ts";

const initialSettings = {
  language: "en",
  theme: "auto",
  accentColor: "#8563d6",
  autoRefresh: true,
  startupBehavior: "showWindow",
  prioritizeRunningGames: false,
  hiddenExecutables: [] as string[],
};

test("queued updates use the latest saved value and retain saving state", async () => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let entered!: () => void;
  const started = new Promise<void>((resolve) => {
    entered = resolve;
  });
  let first = true;
  const saved = structuredClone(initialSettings);
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string, args: { setting?: { key: string; value: string[] } }) {
          if (command === "get_ui_settings") return structuredClone(saved);
          if (command === "get_tray_enabled") return true;
          if (command === "get_windows_startup_status") return { available: true, enabled: false };
          if (command === "get_playtime_settings")
            return { activeOnly: false, displayDays: false, displayFormat: "colon" };
          if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
          if (command === "get_sandboxie_settings")
            return { enabled: false, installDir: null, defaultBox: "DefaultBox", keepVolume: true };
          if (command === "set_ui_setting" && args.setting) {
            if (first) {
              first = false;
              entered();
              await gate;
            }
            saved.hiddenExecutables = args.setting.value;
            return;
          }
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    },
  });

  await initializeSettings();
  const one = updateUiSetting("hiddenExecutables", (current) => [...current, "one.exe"]);
  await started;
  const two = updateUiSetting("hiddenExecutables", (current) => [...current, "two.exe"]);
  assert.equal(isSettingSaving("hiddenExecutables"), true);
  release();
  assert.equal(await one, true);
  assert.equal(await two, true);
  assert.deepEqual(saved.hiddenExecutables, ["one.exe", "two.exe"]);
  assert.deepEqual(getUiSettings().hiddenExecutables, saved.hiddenExecutables);
  assert.equal(isSettingSaving("hiddenExecutables"), false);
});

test("running priority stays unchanged on save failure and survives reload after success", async () => {
  let fail = true;
  const saved = structuredClone(initialSettings);
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string, args?: { setting: { key: string; value: boolean } }) {
          if (command === "get_ui_settings") return structuredClone(saved);
          if (command === "get_tray_enabled") return true;
          if (command === "get_windows_startup_status") return { available: true, enabled: false };
          if (command === "get_playtime_settings")
            return { activeOnly: false, displayDays: false, displayFormat: "colon" };
          if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
          if (command === "get_sandboxie_settings")
            return { enabled: false, installDir: null, defaultBox: "DefaultBox", keepVolume: true };
          if (command === "set_ui_setting" && args?.setting.key === "prioritizeRunningGames") {
            if (fail) throw new Error("write failed");
            saved.prioritizeRunningGames = args.setting.value;
            return;
          }
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    },
  });
  await initializeSettings();
  assert.equal(await setUiSetting("prioritizeRunningGames", true), false);
  assert.equal(getUiSettings().prioritizeRunningGames, false);
  assert.equal(getSettingsNotices().at(-1)?.message, "common.settingsSaveError");
  fail = false;
  assert.equal(await setUiSetting("prioritizeRunningGames", true), true);
  await initializeSettings();
  assert.equal(getUiSettings().prioritizeRunningGames, true);
  const notice = getSettingsNotices().at(-1);
  assert.ok(notice);
  dismissSettingsNotice(notice.id);
});

test("failed saves remain visible until dismissed and do not block later saves", async () => {
  let failures = 2;
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string) {
          if (command === "get_ui_settings") return structuredClone(initialSettings);
          if (command === "get_tray_enabled") return true;
          if (command === "get_windows_startup_status") return { available: true, enabled: false };
          if (command === "get_playtime_settings")
            return { activeOnly: false, displayDays: false, displayFormat: "colon" };
          if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
          if (command === "get_sandboxie_settings")
            return { enabled: false, installDir: null, defaultBox: "DefaultBox", keepVolume: true };
          if (command === "set_ui_setting" && failures > 0) {
            failures -= 1;
            throw new Error("write failed");
          }
          if (command === "set_ui_setting") return;
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    },
  });
  await initializeSettings();
  assert.equal(await setUiSetting("autoRefresh", false, "home.saveAutoRefreshError"), false);
  assert.equal(getUiSettings().autoRefresh, true);
  assert.equal(getSettingsNotices().at(-1)?.message, "home.saveAutoRefreshError");
  assert.equal(await setUiSetting("autoRefresh", false, "home.saveAutoRefreshError"), false);
  assert.equal(getSettingsNotices().length, 1);
  assert.equal(await setUiSetting("autoRefresh", false), true);
  assert.equal(getUiSettings().autoRefresh, false);
  const notice = getSettingsNotices().at(-1);
  assert.ok(notice);
  dismissSettingsNotice(notice.id);
  assert.equal(getSettingsNotices().length, 0);
});

test("changing the sort resets the saved direction without changing it on failure", async () => {
  let fail = true;
  const saved = { ...structuredClone(initialSettings), gameSort: "recently_played", gameSortReversed: true };
  const writes: Array<{ key: string; value: string | boolean }> = [];
  Object.assign(globalThis, {
    window: {
      __TAURI_INTERNALS__: {
        async invoke(command: string, args?: { setting: { key: string; value: string | boolean } }) {
          if (command === "get_ui_settings") return structuredClone(saved);
          if (command === "get_tray_enabled") return true;
          if (command === "get_windows_startup_status") return { available: true, enabled: false };
          if (command === "get_playtime_settings")
            return { activeOnly: false, displayDays: false, displayFormat: "colon" };
          if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
          if (command === "get_sandboxie_settings")
            return { enabled: false, installDir: null, defaultBox: "DefaultBox", keepVolume: true };
          if (command === "set_ui_setting" && args) {
            if (fail) throw new Error("write failed");
            writes.push(args.setting);
            if (args.setting.key === "gameSort" && typeof args.setting.value === "string") {
              saved.gameSort = args.setting.value;
              saved.gameSortReversed = false;
            } else if (args.setting.key === "gameSortReversed" && typeof args.setting.value === "boolean") {
              saved.gameSortReversed = args.setting.value;
            }
            return;
          }
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    },
  });
  await initializeSettings();
  assert.equal(await setUiSetting("gameSort", "furigana"), false);
  assert.equal(getUiSettings().gameSortReversed, true);
  fail = false;
  assert.equal(await setUiSetting("gameSort", "furigana"), true);
  assert.equal(getUiSettings().gameSort, "furigana");
  assert.equal(getUiSettings().gameSortReversed, false);
  assert.equal(await setUiSetting("gameSortReversed", true), true);
  assert.deepEqual(writes, [
    { key: "gameSort", value: "furigana" },
    { key: "gameSortReversed", value: true },
  ]);
  await initializeSettings();
  assert.equal(getUiSettings().gameSort, "furigana");
  assert.equal(getUiSettings().gameSortReversed, true);
});
