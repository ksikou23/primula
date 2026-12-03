// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SandboxieNotifications } from "../../src/features/games/SandboxieNotifications";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ sandboxie: { enabled: true } }),
  refreshSandboxieSettings: async () => true,
}));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  mocks.invoke.mockReset();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

it("requires confirmation before switching a detected game", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_sandboxie_notices")
      return {
        notices: [{ key: "key", kind: "switch", gameId: "game", title: "Game", boxes: ["BoxA"] }],
        failed: false,
      };
    if (command === "accept_sandboxie_notice") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(<SandboxieNotifications />));
  const apply = Array.from(container.querySelectorAll("button")).find(
    (button) => button.textContent === "sandboxieNotices.apply",
  );
  await act(async () => {
    apply!.click();
  });
  expect(mocks.invoke).not.toHaveBeenCalledWith("accept_sandboxie_notice", expect.anything());
  const confirm = Array.from(document.body.querySelectorAll("button")).find(
    (button) => button.textContent === "sandboxieNotices.confirm",
  );
  await act(async () => {
    confirm!.click();
  });
  expect(mocks.invoke).toHaveBeenCalledWith("accept_sandboxie_notice", { key: "key" });
});

it("warns about multiple boxes without offering an automatic switch", async () => {
  mocks.invoke.mockResolvedValue({
    notices: [{ key: "multi", kind: "multipleBoxes", gameId: "game", title: "Game", boxes: ["BoxA", "BoxB"] }],
    failed: false,
  });
  await act(async () => root.render(<SandboxieNotifications />));
  expect(container.textContent).toContain("sandboxieNotices.multipleBoxes");
  expect(container.textContent).not.toContain("sandboxieNotices.apply");
});

it("shows the unavailable notice and clears it after recovery", async () => {
  vi.useFakeTimers();
  try {
    mocks.invoke.mockResolvedValueOnce({ notices: [], failed: false, unavailable: true });
    mocks.invoke.mockResolvedValue({ notices: [], failed: false, unavailable: false });
    await act(async () => root.render(<SandboxieNotifications />));
    expect(container.textContent).toContain("sandboxieNotices.unavailable");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(container.textContent).not.toContain("sandboxieNotices.unavailable");
  } finally {
    vi.useRealTimers();
  }
});

it("closes a pending switch confirmation when integration becomes unavailable", async () => {
  vi.useFakeTimers();
  try {
    mocks.invoke.mockResolvedValueOnce({
      notices: [{ key: "key", kind: "switch", gameId: "game", title: "Game", boxes: ["BoxA"] }],
      failed: false,
      unavailable: false,
    });
    mocks.invoke.mockResolvedValue({ notices: [], failed: false, unavailable: true });
    await act(async () => root.render(<SandboxieNotifications />));
    const apply = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "sandboxieNotices.apply",
    );
    await act(async () => {
      apply!.click();
    });
    expect(document.body.textContent).toContain("sandboxieNotices.confirmTitle");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(document.body.textContent).not.toContain("sandboxieNotices.confirmTitle");
    expect(container.textContent).toContain("sandboxieNotices.unavailable");
  } finally {
    vi.useRealTimers();
  }
});
