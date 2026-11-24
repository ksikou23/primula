// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { DailyReviewFeature } from "../../src/features/playtime/DailyReviewFeature";

const mocks = vi.hoisted(() => ({ listen: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));

it("reconnects a temporary subscription failure before displaying an error", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.listen.mockRejectedValueOnce(new Error("failed")).mockResolvedValue(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<DailyReviewFeature />));
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(mocks.listen).toHaveBeenCalledTimes(2);
    await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
    expect(container.textContent).not.toContain("history.autoUpdateError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
  }
});
