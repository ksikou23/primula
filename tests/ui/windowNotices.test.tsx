// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WindowFeature } from "../../src/features/window/WindowFeature";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    values: { autoRefresh: true, hiddenExecutables: [], erogamescapeOnRegistration: false },
    saving: {},
  }),
  setUiSetting: vi.fn(),
  updateUiSetting: vi.fn(),
}));

const windows = [
  {
    title: "Test",
    exeName: "test.exe",
    exePath: "C:\\test.exe",
    exePathError: null,
    lastActive: null,
  },
];
let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockReset();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function openWindowList() {
  await act(async () => root.render(<WindowFeature />));
  const open = Array.from(container.querySelectorAll("button")).find(
    (element) => element.textContent === "home.showWindowList",
  );
  await act(async () => {
    open!.click();
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

it.each(["list_windows", "registered_window_paths"])(
  "retries automatic %s failures, shows persistent errors after three seconds",
  async (failedCommand) => {
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === failedCommand) throw new Error("failed");
      if (command === "list_windows") return windows;
      if (command === "registered_window_paths") return [];
      if (command === "window_executable_icon") return null;
      throw new Error(`Unexpected command: ${command}`);
    });
    await openWindowList();
    const message = failedCommand === "list_windows" ? "home.loadError" : "home.registeredWindowsCheckError";
    expect(container.textContent).not.toContain(message);
    if (failedCommand === "registered_window_paths") {
      expect(container.querySelector<HTMLButtonElement>('button[aria-label="home.registerWindow"]')?.disabled).toBe(
        true,
      );
    }
    await advance(2999);
    expect(container.textContent).not.toContain(message);
    await advance(1);
    expect(container.textContent).toContain(message);
    expect(mocks.invoke.mock.calls.filter(([command]) => command === failedCommand).length).toBeGreaterThan(1);
  },
);

it("suppresses a recovered automatic failure but shows a manual failure immediately", async () => {
  let fail = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_windows") {
      if (fail) throw new Error("failed");
      return windows;
    }
    if (command === "registered_window_paths") return [];
    if (command === "window_executable_icon") return null;
    throw new Error(`Unexpected command: ${command}`);
  });

  await openWindowList();
  fail = false;
  await advance(1000);
  await advance(3000);
  expect(container.textContent).not.toContain("home.loadError");
  fail = true;
  const button = Array.from(container.querySelectorAll("button")).find(
    (element) => element.textContent === "home.loadWindows",
  );
  expect(button).toBeDefined();
  await act(async () => {
    button!.click();
  });
  expect(container.textContent).toContain("home.loadError");
});

it("asks before registering normally when Sandboxie detection fails", async () => {
  mocks.invoke.mockImplementation(async (command: string, args?: { allowUnverified?: boolean }) => {
    if (command === "list_windows") return [{ ...windows[0], processId: 123 }];
    if (command === "registered_window_paths") return [];
    if (command === "window_executable_icon") return null;
    if (command === "register_game") {
      if (!args?.allowUnverified) throw "sandboxie_detection_error";
      return "game";
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  await openWindowList();
  const register = container.querySelector<HTMLButtonElement>('button[aria-label="home.registerWindow"]');
  expect(register).not.toBeNull();
  await act(async () => {
    register!.click();
  });
  expect(document.body.textContent).toContain("home.sandboxieDetectionDescription");
  expect(mocks.invoke).toHaveBeenCalledWith("register_game", {
    exePath: "C:\\test.exe",
    title: "Test",
    processId: 123,
  });
  const confirm = Array.from(document.body.querySelectorAll("button")).find(
    (button) => button.textContent === "home.sandboxieRegisterNormal",
  );
  await act(async () => {
    confirm!.click();
  });
  expect(mocks.invoke).toHaveBeenCalledWith("register_game", {
    exePath: "C:\\test.exe",
    title: "Test",
    processId: 123,
    allowUnverified: true,
  });
});

it("lists windows only while the list is open", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_windows") return windows;
    if (command === "registered_window_paths") return [];
    if (command === "window_executable_icon") return null;
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(<WindowFeature />));
  await advance(10_000);
  expect(mocks.invoke).not.toHaveBeenCalled();

  const open = Array.from(container.querySelectorAll("button")).find(
    (element) => element.textContent === "home.showWindowList",
  );
  await act(async () => {
    open!.click();
  });
  expect(mocks.invoke).toHaveBeenCalledWith("list_windows");
  expect(container.textContent).toContain("Test");

  const close = Array.from(container.querySelectorAll("button")).find(
    (element) => element.textContent === "common.close",
  );
  await act(async () => {
    close!.click();
  });
  mocks.invoke.mockClear();
  await advance(10_000);
  expect(mocks.invoke).not.toHaveBeenCalled();
  expect(document.activeElement?.textContent).toBe("home.showWindowList");
});
