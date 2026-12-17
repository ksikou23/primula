// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { PlaytimeHistory } from "../../src/features/playtime/PlaytimeHistory";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }) }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => null }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistoryDateSelector", () => ({
  PlaytimeHistoryDateSelector: () => null,
}));

it("hides the game title in game history but keeps it in the daily review", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_playtime_days") return [];
    if (command === "get_playtime_settings") return { displayDays: false, displayFormat: "colon" };
    if (command === "get_playtime_history")
      return {
        date: "2026-01-01",
        activities: [
          {
            gameId: "game-1",
            title: "Game title",
            playtimeSeconds: 3600,
            activityMinutes: [0b11100000, 0b1, ...Array(178).fill(0)],
          },
        ],
      };
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  try {
    await act(async () => root.render(<PlaytimeHistory gameId="game-1" saved={saved} />));
    expect(container.textContent).not.toContain("Game title");
    expect(container.textContent).toContain("history.dailyTotal");
    expect(container.textContent).toContain("00:05–00:09");
    await act(async () => root.render(<PlaytimeHistory saved={saved} onOpenGame={openGame} />));
    expect(container.textContent).toContain("Game title");
    const links = Array.from(container.querySelectorAll("button")).filter(
      (button) => button.textContent === "Game title" || button.getAttribute("aria-label") === "games.openDetails",
    );
    expect(links).toHaveLength(2);
    for (const link of links) await act(async () => link.click());
    expect(openGame.mock.calls).toEqual([
      ["game-1", "2026-01-01"],
      ["game-1", "2026-01-01"],
    ]);
    // Reopened for a day other than the shared one, as when coming back from a game.
    await act(async () =>
      root.render(
        <PlaytimeHistory
          key="returned"
          saved={saved}
          initialHistory={{ date: "2026-01-02", activities: [] }}
          initialSettings={{ activeOnly: false, displayDays: false, displayFormat: "colon" }}
          initialDate="2026-01-01"
          onOpenGame={openGame}
        />,
      ),
    );
    expect(mocks.invoke).toHaveBeenCalledWith("get_playtime_history", { gameId: null, date: "2026-01-01" });
    expect(container.textContent).toContain("Game title");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});
