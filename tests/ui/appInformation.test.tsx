// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { AppInformation } from "../../src/features/settings/general/AppInformation";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

it("opens the settings folder and allows retrying after an error", async () => {
  let reject!: (error: Error) => void;
  mocks.invoke.mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }));
  mocks.invoke.mockResolvedValueOnce(undefined);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<AppInformation />));
    const button = container.querySelector("button")!;
    await act(async () => { button.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("open_settings_folder");
    expect(button.disabled).toBe(true);
    await act(async () => { reject(new Error("open failed")); });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("settings.general.openSettingsFolderError");
    expect(button.disabled).toBe(false);
    await act(async () => { button.click(); });
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
});
