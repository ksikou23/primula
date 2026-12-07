// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { PlaytimeSettings } from "../../src/features/settings/general/PlaytimeSettings";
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
  document.body.innerHTML = "";
});

async function renderSettings(shownPeriodIds: number[]) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return { startupBehavior: "showWindow" };
    if (command === "get_tray_enabled") return true;
    if (command === "get_windows_startup_status") return { available: true, enabled: false };
    if (command === "get_playtime_settings")
      return {
        activeOnly: false,
        displayDays: false,
        displayFormat: "colon",
        idleDetection: true,
        idleReviewRequired: true,
      };
    if (command === "get_background_mute_settings") return { enabled: false, delaySeconds: 5 };
    if (command === "get_sandboxie_settings") return { enabled: false, installDir: null, defaultBox: "DefaultBox" };
    if (command === "get_idle_periods") return shownPeriodIds.map((periodId) => ({ periodId }));
    if (command === "set_playtime_settings" || command === "acknowledge_idle_periods") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => root.render(<PlaytimeSettings />));
  return root;
}

const reviewSwitch = () =>
  document.querySelector<HTMLElement>('[role="switch"][aria-describedby="playtime-idleReviewRequired-description"]')!;
const button = (label: string) =>
  Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((item) => item.textContent === label);
const turnedOff = { settings: expect.objectContaining({ idleReviewRequired: false }) };

it("asks before turning the required review off while notices are shown and marks them reviewed", async () => {
  const root = await renderSettings([3, 5]);
  try {
    await act(async () => reviewSwitch().click());
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_playtime_settings", expect.anything());
    expect(document.body.textContent).toContain("playtime.idleReviewOffTitle");

    await act(async () => button("playtime.idleReviewOffAcknowledge")!.click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_playtime_settings", turnedOff);
    expect(mocks.invoke).toHaveBeenCalledWith("acknowledge_idle_periods", { periodIds: [3, 5] });
    expect(reviewSwitch().getAttribute("aria-checked")).toBe("false");
  } finally {
    await act(async () => root.unmount());
  }
});

it("keeps the notices or cancels when asked", async () => {
  const root = await renderSettings([3]);
  try {
    await act(async () => reviewSwitch().click());
    await act(async () => button("common.cancel")!.click());
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_playtime_settings", expect.anything());
    expect(reviewSwitch().getAttribute("aria-checked")).toBe("true");

    await act(async () => reviewSwitch().click());
    await act(async () => button("playtime.idleReviewOffKeep")!.click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_playtime_settings", turnedOff);
    expect(mocks.invoke).not.toHaveBeenCalledWith("acknowledge_idle_periods", expect.anything());
  } finally {
    await act(async () => root.unmount());
  }
});

it("turns the required review off without asking when no notice is shown", async () => {
  const root = await renderSettings([]);
  try {
    await act(async () => reviewSwitch().click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_playtime_settings", turnedOff);
    expect(button("playtime.idleReviewOffAcknowledge")).toBeUndefined();
  } finally {
    await act(async () => root.unmount());
  }
});
