// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { WindowSettings } from "../../src/features/settings/general/WindowSettings";
import { initializeSettings } from "../../src/settings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
});

it("turns remembering the window off and puts the window back to its first size", async () => {
  let resetFails = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return { rememberWindow: true };
    if (command === "get_tray_enabled") return true;
    if (command === "get_windows_startup_status") return { available: false, enabled: null };
    if (command === "get_playtime_settings") return { activeOnly: true, displayDays: false, displayFormat: "colon" };
    if (command === "get_background_mute_settings")
      return { enabled: false, delaySeconds: 5, skipStreamingGames: true };
    if (command === "get_sandboxie_settings") return { enabled: false, installDir: null, defaultBox: "DefaultBox" };
    if (command === "set_ui_setting") return;
    if (command === "reset_window") {
      if (resetFails) throw "window_error";
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const toggle = () => container.querySelector<HTMLButtonElement>('[role="switch"]')!;
  const reset = () =>
    Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "settings.general.window.reset",
    )!;
  try {
    await act(async () => root.render(<WindowSettings />));
    expect(toggle().getAttribute("aria-checked")).toBe("true");

    await act(async () => toggle().click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_ui_setting", { setting: { key: "rememberWindow", value: false } });
    expect(toggle().getAttribute("aria-checked")).toBe("false");

    await act(async () => reset().click());
    expect(mocks.invoke).toHaveBeenCalledWith("reset_window");
    expect(container.querySelector('[role="alert"]')).toBeNull();

    vi.spyOn(console, "error").mockImplementation(() => {});
    resetFails = true;
    await act(async () => reset().click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("settings.general.window.resetError");
    expect(reset().disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
