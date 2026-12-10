// @vitest-environment jsdom
import { act } from "react";
import { expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), initializeSettings: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../../src/App", () => ({ default: () => <div>App</div> }));
vi.mock("../../src/settings", () => ({
  initializeSettings: mocks.initializeSettings,
}));

// Importing the whole app counts toward the test time and can exceed the default 5 seconds on a busy PC.
it("offers the settings folder when startup cannot load settings", async () => {
  mocks.initializeSettings.mockRejectedValue(new Error("settings unavailable"));
  let openCalls = 0;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "log_startup_timings") return Promise.resolve();
    if (command === "open_settings_folder") {
      openCalls += 1;
      return openCalls === 1 ? Promise.reject(new Error("open failed")) : Promise.resolve();
    }
    return Promise.reject(new Error(`Unexpected command: ${command}`));
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  container.id = "root";
  document.body.appendChild(container);
  try {
    await act(async () => {
      await import("../../src/main");
    });
    const { default: i18n } = await import("../../src/i18n");
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(i18n.t("common.settingsLoadError"));
    expect(mocks.invoke).toHaveBeenCalledWith("log_startup_timings", {
      timings: expect.objectContaining({ outcome: "settings_error", settingsMs: expect.any(Number) }),
    });
    const button = container.querySelector("button");
    expect(button).not.toBeNull();
    expect(button?.textContent).toBe(i18n.t("settings.general.openSettingsFolder"));
    await act(async () => {
      button!.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("open_settings_folder");
    expect(container.querySelectorAll('[role="alert"]')[1]?.textContent).toBe(
      i18n.t("settings.general.openSettingsFolderError"),
    );
    await act(async () => {
      button!.click();
    });
    expect(openCalls).toBe(2);
    expect(container.querySelectorAll('[role="alert"]')).toHaveLength(1);
  } finally {
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
}, 30_000);
