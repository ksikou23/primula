// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { PlaytimeHistory } from "../../src/features/playtime/PlaytimeHistory";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("../../src/features/playtime/IdlePeriods", () => ({ IdlePeriodList: () => null }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));

it.each(["game", undefined])(
  "charts the days around the selected one and shows the day whose bar is pressed (game: %s)",
  async (gameId) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 1, 28, 12));
    mocks.invoke.mockImplementation(async (command: string, args?: { date: string }) => {
      if (command === "get_playtime_days")
        return [
          { date: "2026-01-10", playtimeSeconds: 600 },
          { date: "2026-02-20", playtimeSeconds: 3600 },
        ];
      if (command === "get_playtime_history") return { date: args!.date, activities: [] };
      throw new Error(`Unexpected command: ${command}`);
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const bars = () => Array.from(container.querySelectorAll<HTMLButtonElement>('[role="group"] button'));
    const pressed = () => bars().find((bar) => bar.getAttribute("aria-pressed") === "true");
    try {
      await act(async () =>
        root.render(
          <PlaytimeHistory
            gameId={gameId}
            saved={{ initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 }}
            initialHistory={{ date: "2026-02-28", activities: [] }}
            initialSettings={{ activeOnly: false, displayDays: false, displayFormat: "colon" }}
          />,
        ),
      );
      expect(bars()).toHaveLength(30);
      // Only days with records and today can be shown.
      expect(bars().filter((bar) => !bar.disabled)).toHaveLength(2);
      expect(pressed()?.getAttribute("aria-label")).toContain("2/28");

      const recorded = bars().find((bar) => bar.getAttribute("aria-label")?.includes("2/20"))!;
      expect(recorded.getAttribute("aria-label")).toContain("1:00");
      await act(async () => recorded.click());
      expect(mocks.invoke).toHaveBeenCalledWith("get_playtime_history", { gameId: gameId ?? null, date: "2026-02-20" });
      expect(pressed()).toBe(recorded);

      await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="history.previousDay"]')!.click());
      expect(pressed()?.getAttribute("aria-label")).toContain("1/10");
      expect(container.textContent).toContain("history.dayRange");
    } finally {
      await act(async () => root.unmount());
      container.remove();
      mocks.invoke.mockReset();
      vi.useRealTimers();
    }
  },
);
