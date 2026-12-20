// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { DailyReviewFeature } from "../../src/features/playtime/DailyReviewFeature";
import { initializeGameData, disposeGameData } from "../../src/gameData";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("@/settings", () => ({ useSettingsSnapshot: () => ({ playtime: {} }) }));

it("reconnects a temporary subscription failure before displaying an error", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  let saves = 0;
  mocks.listen.mockImplementation(async (name: string) => {
    if (name === "playtime-saved" && ++saves === 1) throw new Error("failed");
    return () => {};
  });
  mocks.invoke.mockResolvedValue({ games: [], brands: { brands: [], games: [] }, latestHistory: [] });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () =>
      root.render(<DailyReviewFeature reviewPeriod={null} onReviewPeriodChange={() => {}} onOpenGame={() => {}} />),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(mocks.listen.mock.calls.filter(([name]) => name === "playtime-saved")).toHaveLength(2);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(container.textContent).not.toContain("history.autoUpdateError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    disposeGameData();
    mocks.invoke.mockReset();
    mocks.listen.mockReset();
    vi.useRealTimers();
    vi.restoreAllMocks();
  }
});
