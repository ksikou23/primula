// @vitest-environment jsdom
import { act } from "react";
import { expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), initializeSettings: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../../src/App", () => ({ default: () => <div>App ready</div> }));
vi.mock("../../src/settings", () => ({ initializeSettings: mocks.initializeSettings }));
vi.mock("../../src/i18n", () => ({
  default: { t: (key: string) => key },
  initializeLanguage: async () => {},
}));
vi.mock("../../src/theme", () => ({ initializeTheme: () => {} }));

it("starts the app after the game database is ready", async () => {
  mocks.initializeSettings.mockResolvedValue(undefined);
  mocks.invoke.mockResolvedValue(undefined);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  container.id = "root";
  document.body.appendChild(container);
  try {
    await act(async () => { await import("../../src/main"); });
    expect(mocks.invoke).toHaveBeenCalledWith("check_game_database");
    expect(container.textContent).toBe("App ready");
  } finally {
    container.remove();
    mocks.invoke.mockReset();
  }
});
