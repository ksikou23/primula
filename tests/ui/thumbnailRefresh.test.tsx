// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { ThumbnailSettings } from "../../src/features/settings/general/ThumbnailSettings";

type Progress = { completed: number; total: number; failed: number };
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), invalidate: vi.fn(), prefetch: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: mocks.invoke,
  Channel: class {
    constructor(public onmessage: (progress: Progress) => void) {}
  },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string, values?: object) => `${key}${values ? JSON.stringify(values) : ""}` }),
}));
vi.mock("../../src/settings", () => ({
  useSettingsSnapshot: () => ({
    values: { thumbnailPriority: ["fanza", "booth", "dlsite", "steam", "exe"] },
    saving: {},
  }),
  setUiSetting: vi.fn(),
}));
vi.mock("../../src/features/games/thumbnailRequests", () => ({
  invalidateThumbnailCache: mocks.invalidate,
  prefetchThumbnails: mocks.prefetch,
}));

it("retains progress across navigation and displays the final partial result", async () => {
  let resolve!: (progress: Progress) => void;
  const pending = new Promise<Progress>((done) => {
    resolve = done;
  });
  let channel!: { onmessage: (progress: Progress) => void };
  mocks.invoke.mockImplementation((command: string, args: { onProgress: typeof channel }) => {
    expect(command).toBe("refresh_all_game_thumbnails");
    channel = args.onProgress;
    return pending;
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const refreshButton = () =>
    Array.from(container.querySelectorAll("button")).find((button) =>
      button.textContent?.startsWith("thumbnail.refresh"),
    )!;
  try {
    await act(async () => root.render(<ThumbnailSettings />));
    await act(async () => refreshButton().click());
    expect(refreshButton().disabled).toBe(true);
    await act(async () => channel.onmessage({ completed: 1, total: 3, failed: 1 }));
    expect(container.textContent).toContain('thumbnail.refreshProgress{"completed":1,"total":3,"failed":1}');
    await act(async () => root.render(null));
    await act(async () => channel.onmessage({ completed: 2, total: 3, failed: 1 }));
    await act(async () => root.render(<ThumbnailSettings />));
    expect(refreshButton().disabled).toBe(true);
    expect(container.textContent).toContain('thumbnail.refreshProgress{"completed":2,"total":3,"failed":1}');
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    await act(async () => resolve({ completed: 3, total: 3, failed: 1 }));
    expect(refreshButton().disabled).toBe(false);
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'thumbnail.refreshPartial{"completed":3,"total":3,"failed":1}',
    );
    expect(mocks.invalidate).toHaveBeenCalledOnce();
    expect(mocks.prefetch).toHaveBeenCalledOnce();
    await act(async () => channel.onmessage({ completed: 2, total: 3, failed: 1 }));
    expect(refreshButton().disabled).toBe(false);
    expect(container.textContent).not.toContain("thumbnail.refreshProgress");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.clearAllMocks();
  }
});

it("shows a setup failure and allows a retry", async () => {
  mocks.invoke.mockRejectedValueOnce(new Error("database error"));
  mocks.invoke.mockResolvedValueOnce({ completed: 0, total: 0, failed: 0 });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<ThumbnailSettings />));
    const refresh = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "thumbnail.refreshAll",
    )!;
    await act(async () => refresh.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("thumbnail.refreshError");
    expect(refresh.disabled).toBe(false);
    await act(async () => refresh.click());
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.textContent).toContain("thumbnail.refreshEmpty");
    expect(refresh.disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    vi.clearAllMocks();
  }
});
