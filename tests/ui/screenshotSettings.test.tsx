// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ScreenshotSettings } from "../../src/features/settings/launch/ScreenshotSettings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  mocks.invoke.mockReset();
});

function mockBackend(saveError?: string) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_screenshot_settings") {
      return { folder: null, hotkey: null, defaultFolder: "C:\\Users\\User\\Pictures\\Primula" };
    }
    if (command === "set_screenshot_settings" && saveError) throw saveError;
    return undefined;
  });
}

const hotkeyButton = () => container.querySelector<HTMLButtonElement>("button[aria-pressed]")!;

async function press(init: KeyboardEventInit) {
  await act(async () => {
    hotkeyButton().dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, ...init }));
  });
}

it("records a hotkey from the keys pressed, ignoring modifiers alone", async () => {
  mockBackend();
  await act(async () => root.render(<ScreenshotSettings />));
  expect(hotkeyButton().textContent).toBe("settings.launch.screenshots.noHotkey");
  expect(container.querySelector("input")!.placeholder).toBe("C:\\Users\\User\\Pictures\\Primula");

  await act(async () => hotkeyButton().click());
  expect(hotkeyButton().textContent).toBe("settings.launch.screenshots.pressKeys");
  await press({ code: "ControlLeft", ctrlKey: true });
  expect(mocks.invoke).not.toHaveBeenCalledWith("set_screenshot_settings", expect.anything());
  await press({ code: "KeyS", ctrlKey: true, shiftKey: true });
  expect(mocks.invoke).toHaveBeenCalledWith("set_screenshot_settings", {
    settings: { folder: null, hotkey: { ctrl: true, alt: false, shift: true, key: "KeyS" } },
  });
  expect(hotkeyButton().textContent).toBe("Ctrl + Shift + S");

  await act(async () => container.querySelectorAll("button")[1].click());
  expect(mocks.invoke).toHaveBeenLastCalledWith("set_screenshot_settings", {
    settings: { folder: null, hotkey: null },
  });
  expect(hotkeyButton().textContent).toBe("settings.launch.screenshots.noHotkey");
});

it("cancels recording with Escape", async () => {
  mockBackend();
  await act(async () => root.render(<ScreenshotSettings />));
  await act(async () => hotkeyButton().click());
  await press({ code: "Escape" });
  expect(hotkeyButton().textContent).toBe("settings.launch.screenshots.noHotkey");
  expect(mocks.invoke).not.toHaveBeenCalledWith("set_screenshot_settings", expect.anything());
});

it("tells when another app uses the hotkey and keeps the previous one", async () => {
  mockBackend("hotkey_in_use");
  await act(async () => root.render(<ScreenshotSettings />));
  await act(async () => hotkeyButton().click());
  await press({ code: "F12" });
  expect(container.querySelector('[role="alert"]')!.textContent).toBe("settings.launch.screenshots.hotkeyInUse");
  expect(hotkeyButton().textContent).toBe("settings.launch.screenshots.noHotkey");
});
