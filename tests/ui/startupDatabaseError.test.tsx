// @vitest-environment jsdom
import { act } from "react";
import { expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), initializeSettings: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../../src/App", () => ({ default: () => <div>App</div> }));
vi.mock("../../src/settings", () => ({ initializeSettings: mocks.initializeSettings }));
vi.mock("../../src/i18n", () => ({
  default: { t: (key: string) => key },
  initializeLanguage: async () => {},
}));
vi.mock("../../src/theme", () => ({ initializeTheme: () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

// Importing the whole app counts toward the test time and can exceed the default 5 seconds on a busy PC.
it("reports game database initialization errors instead of showing the app", async () => {
  mocks.initializeSettings.mockResolvedValue(undefined);
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "check_game_database") throw new Error("database unavailable");
    if (command === "get_audio_notices") return [];
    if (command === "get_audio_shutdown_status") return { shutdownFailed: true };
    if (command === "get_playtime_status") return { games: [], notices: [], shutdownFailed: false };
    if (command === "resolve_audio_shutdown") return;
    if (command === "log_startup_timings") return;
    throw new Error(`Unexpected command: ${command}`);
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
    expect(mocks.invoke).toHaveBeenCalledWith("check_game_database");
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("common.databaseLoadError");
    expect(container.textContent).toContain("common.databaseBackups");
    expect(container.textContent).toContain("settings.general.openSettingsFolder");
    expect(container.textContent).not.toContain("App");
    expect(mocks.invoke).toHaveBeenCalledWith("log_startup_timings", {
      timings: expect.objectContaining({ outcome: "database_error", databaseCheckMs: expect.any(Number) }),
    });
    const quit = Array.from(document.querySelectorAll("button")).find(
      (button) => button.textContent === "audio.quitAnyway",
    );
    expect(quit).toBeDefined();
    await act(async () => {
      quit!.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("resolve_audio_shutdown", { force: true });
  } finally {
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
}, 30_000);
