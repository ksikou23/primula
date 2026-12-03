// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { RemoteStartupNotification } from "../../src/features/settings/remote/RemoteStartupNotification";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.useRealTimers();
});

it("shows startup failures across screens and clears the notice after recovery", async () => {
  vi.useFakeTimers();
  mocks.invoke
    .mockResolvedValueOnce({ starting: true, error: null })
    .mockResolvedValueOnce({ starting: false, error: "port in use" })
    .mockResolvedValueOnce({ starting: false, error: null });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteStartupNotification />));
    expect(container.querySelector('[role="alert"]')).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("port in use");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows localized guidance for missing runtime dependencies", async () => {
  mocks.invoke.mockResolvedValue({ starting: false, error: "remote_dependency_missing" });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteStartupNotification />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.missingRuntime");
    expect(container.textContent).not.toContain("remote_dependency_missing");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
