// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { BackgroundMuteSettings } from "../../src/features/settings/launch/BackgroundMuteSettings";
import { PlaytimeSettings } from "../../src/features/settings/general/PlaytimeSettings";
import { TraySettings } from "../../src/features/settings/general/TraySettings";
import { dismissSettingsNotice, getSettingsNotices, initializeSettings } from "../../src/settings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
  for (const notice of getSettingsNotices()) dismissSettingsNotice(notice.id);
});

it("shows startup settings immediately and retains successful changes across remounts", async () => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return {};
    if (command === "get_tray_enabled") return true;
    if (command === "get_playtime_settings") return { activeOnly: true, displayDays: false, displayFormat: "colon" };
    if (command === "get_background_mute_settings") return { enabled: true, delaySeconds: 12 };
    if (command === "set_playtime_settings") { await gate; return; }
    if (command === "set_tray_enabled" || command === "set_background_mute_settings") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = (key: string) => root.render(<div key={key}>
    <TraySettings /><PlaytimeSettings /><BackgroundMuteSettings />
  </div>);
  const switches = () => Array.from(container.querySelectorAll<HTMLButtonElement>('[role="switch"]'));
  try {
    await act(async () => render("first"));
    expect(switches().map((button) => button.getAttribute("aria-checked"))).toEqual(["true", "true", "false", "true"]);
    expect(container.querySelector<HTMLSelectElement>("#playtime-displayFormat")!.value).toBe("colon");
    expect(container.querySelector<HTMLInputElement>('input[type="number"]')!.value).toBe("12");
    expect(mocks.invoke).toHaveBeenCalledTimes(4);
    await act(async () => { switches()[1].click(); });
    expect(switches()[1].getAttribute("aria-disabled")).toBe("true");
    expect(switches()[1].getAttribute("aria-checked")).toBe("true");
    await act(async () => release());
    expect(switches()[1].getAttribute("aria-checked")).toBe("false");
    await act(async () => { switches()[0].click(); switches()[3].click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("set_tray_enabled", { enabled: false });
    expect(mocks.invoke).toHaveBeenCalledWith("set_playtime_settings", {
      settings: { activeOnly: false, displayDays: false, displayFormat: "colon" },
    });
    expect(mocks.invoke).toHaveBeenCalledWith("set_background_mute_settings", {
      settings: { enabled: false, delaySeconds: 12 },
    });
    await act(async () => render("second"));
    expect(switches().map((button) => button.getAttribute("aria-checked"))).toEqual(["false", "false", "false", "false"]);
    expect(mocks.invoke).toHaveBeenCalledTimes(7);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps failed settings saves unchanged and reloads the actual tray state", async () => {
  let trayReads = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return {};
    if (command === "get_tray_enabled") { trayReads += 1; return trayReads === 1; }
    if (command === "get_playtime_settings") return { activeOnly: true, displayDays: false, displayFormat: "colon" };
    if (command === "get_background_mute_settings") return { enabled: true, delaySeconds: 12 };
    if (command === "set_tray_enabled" || command === "set_playtime_settings" || command === "set_background_mute_settings") {
      throw new Error("save failed");
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<><TraySettings /><PlaytimeSettings /><BackgroundMuteSettings /></>));
    const switches = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="switch"]'));
    await act(async () => { switches[0].click(); switches[1].click(); switches[3].click(); });
    expect(switches.map((button) => button.getAttribute("aria-checked"))).toEqual(["false", "true", "false", "true"]);
    expect(trayReads).toBe(2);
    expect(getSettingsNotices().map((notice) => notice.message)).toEqual(expect.arrayContaining([
      "settings.general.tray.saveError", "playtime.saveSettingsError", "settings.launch.backgroundMute.saveError",
    ]));
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("fails startup when a required setting cannot be loaded", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_background_mute_settings") throw new Error("unavailable");
    return {};
  });
  await expect(initializeSettings()).rejects.toThrow("unavailable");
});

it("allows retry when the tray state cannot be reloaded after a failed save", async () => {
  let trayReads = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return {};
    if (command === "get_tray_enabled") {
      trayReads += 1;
      if (trayReads === 2) throw new Error("reload failed");
      return trayReads === 1;
    }
    if (command === "get_playtime_settings") return { activeOnly: false, displayDays: false, displayFormat: "colon" };
    if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
    if (command === "set_tray_enabled") throw new Error("save failed");
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<TraySettings />));
    const tray = container.querySelector<HTMLElement>('[role="switch"]')!;
    await act(async () => { tray.click(); });
    expect(tray.getAttribute("aria-disabled")).toBe("true");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("settings.general.tray.loadError");
    const retry = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "audio.retry")!;
    await act(async () => { retry.click(); });
    expect(tray.getAttribute("aria-checked")).toBe("false");
    expect(tray.getAttribute("aria-disabled")).not.toBe("true");
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
