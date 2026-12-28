// @vitest-environment jsdom
import { act, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { PlaytimeHistory } from "../../src/features/playtime/PlaytimeHistory";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }) }));
vi.mock("../../src/features/playtime/IdlePeriods", () => ({ IdlePeriodList: () => null }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => null }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistoryDateSelector", () => ({
  PlaytimeHistoryDateSelector: ({ dates, onSelectDate }: { dates: string[]; onSelectDate: (date: string) => void }) => (
    <div>
      {dates.map((date) => (
        <button key={date} onClick={() => onSelectDate(date)}>
          {date}
        </button>
      ))}
    </div>
  ),
}));

const day = (date: string) => ({ date, playtimeSeconds: 60 });

it("immediately displays the shared day, loads only date candidates, and preserves the displayed day", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 1, 1, 12));
  let resolveDates!: (days: { date: string; playtimeSeconds: number }[]) => void;
  const dates = new Promise<{ date: string; playtimeSeconds: number }[]>((resolve) => {
    resolveDates = resolve;
  });
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "get_playtime_days") return dates;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const settings = { displayDays: false, displayFormat: "colon" as const, activeOnly: false };
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  const history = {
    date: "2026-01-31",
    activities: [
      { gameId: "game", title: "Previous activity", playtimeSeconds: 10, activityMinutes: Array(180).fill(0) },
    ],
  };
  try {
    await act(async () =>
      root.render(
        <StrictMode>
          <PlaytimeHistory onOpenGame={() => {}} saved={saved} initialHistory={history} initialSettings={settings} />
        </StrictMode>,
      ),
    );
    expect(container.textContent).toContain("Previous activity");
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => resolveDates([day("2026-01-30"), day("2026-01-31")]));
    expect(container.textContent).toContain("Previous activity");
    const updated = {
      ...history,
      activities: [{ ...history.activities[0], title: "Updated activity", playtimeSeconds: 20 }],
    };
    await act(async () =>
      root.render(
        <StrictMode>
          <PlaytimeHistory onOpenGame={() => {}} saved={saved} initialHistory={updated} initialSettings={settings} />
        </StrictMode>,
      ),
    );
    expect(container.textContent).toContain("Updated activity");
    const latest = {
      ...updated,
      date: "2026-02-01",
      activities: [{ ...updated.activities[0], title: "New day activity" }],
    };
    await act(async () =>
      root.render(
        <StrictMode>
          <PlaytimeHistory
            onOpenGame={() => {}}
            saved={{ ...saved, revision: 1, dateRevisions: { "2026-02-01": 1 } }}
            initialHistory={latest}
            initialSettings={settings}
          />
        </StrictMode>,
      ),
    );
    expect(container.textContent).toContain("Updated activity");
    expect(container.textContent).not.toContain("New day activity");
    expect(mocks.invoke.mock.calls.every(([command]) => command === "get_playtime_days")).toBe(true);
    await act(async () =>
      root.render(
        <PlaytimeHistory
          onOpenGame={() => {}}
          key="reopened"
          saved={saved}
          initialHistory={latest}
          initialSettings={settings}
        />,
      ),
    );
    expect(container.textContent).toContain("New day activity");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});

it.each([true, false])(
  "retains a recorded day but advances an empty today at midnight (recorded: %s)",
  async (recorded) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 1, 1, 23, 59, 59));
    mocks.invoke.mockImplementation(async (command: string, args?: { date: string }) => {
      if (command === "get_playtime_days") return recorded ? [day("2026-02-01")] : [];
      if (command === "get_playtime_history") return { date: args!.date, activities: [] };
      throw new Error(`Unexpected command: ${command}`);
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        disconnect() {}
      },
    );
    const container = document.createElement("div");
    const root = createRoot(container);
    const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
    try {
      await act(async () =>
        root.render(
          <PlaytimeHistory
            onOpenGame={() => {}}
            saved={saved}
            initialHistory={{
              date: "2026-02-01",
              activities: recorded
                ? [
                    {
                      gameId: "game",
                      title: "Saved activity",
                      playtimeSeconds: 10,
                      activityMinutes: Array(180).fill(0),
                    },
                  ]
                : [],
            }}
            initialSettings={{ displayDays: false, displayFormat: "colon", activeOnly: false }}
          />,
        ),
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1000);
      });
      const requests = mocks.invoke.mock.calls.filter(([command]) => command === "get_playtime_history");
      if (recorded) {
        expect(requests).toHaveLength(0);
        expect(container.textContent).toContain("Saved activity");
      } else {
        expect(requests).toEqual([["get_playtime_history", { gameId: null, date: "2026-02-02" }]]);
        expect(container.textContent).toContain("history.empty");
      }
    } finally {
      await act(async () => root.unmount());
      mocks.invoke.mockReset();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  },
);

it("delays the loading notice on date changes and resets it for each request", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 1, 1, 12));
  vi.spyOn(console, "error").mockImplementation(() => {});
  const pending = new Map<string, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  mocks.invoke.mockImplementation((command: string, args?: { date: string | null }) => {
    if (command === "get_playtime_days")
      return Promise.resolve([day("2026-01-29"), day("2026-01-30"), day("2026-01-31")]);
    if (command === "get_playtime_settings")
      return Promise.resolve({ displayDays: false, displayFormat: "colon", activeOnly: false });
    if (command === "get_playtime_history")
      return new Promise((resolve, reject) => {
        pending.set(args?.date ?? "initial", { resolve, reject });
      });

    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  const select = (date: string) =>
    Array.from(container.querySelectorAll("button"))
      .find((button) => button.textContent === date)!
      .click();
  const finish = (date: string, key = date) =>
    pending.get(key)!.resolve({
      date,
      activities: [
        { gameId: "game", title: `Activity ${date}`, playtimeSeconds: 1, activityMinutes: Array(180).fill(0) },
      ],
    });
  try {
    await act(async () => root.render(<PlaytimeHistory onOpenGame={() => {}} saved={saved} />));
    expect(container.textContent).toContain("history.loading");
    await act(async () => finish("2026-02-01", "initial"));

    const dateButton = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "2026-01-31",
    )!;
    const dateParent = dateButton.parentElement;
    await act(async () => {
      dateButton.focus();
    });
    await act(async () => select("2026-01-31"));
    expect(container.contains(dateButton)).toBe(true);
    expect(dateButton.parentElement).toBe(dateParent);
    expect(document.activeElement).toBe(dateButton);
    expect(container.textContent).not.toContain("history.loading");
    expect(container.textContent).not.toContain("Activity 2026-02-01");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    await act(async () =>
      root.render(<PlaytimeHistory onOpenGame={() => {}} saved={{ ...saved, revision: 1, resyncRevision: 1 }} />),
    );
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(999);
    });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => finish("2026-01-31"));
    expect(container.contains(dateButton)).toBe(true);
    expect(dateButton.parentElement).toBe(dateParent);
    expect(document.activeElement).toBe(dateButton);
    expect(container.textContent).toContain("Activity 2026-01-31");

    await act(async () => select("2026-01-30"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.textContent).toContain("history.loading");
    await act(async () => select("2026-01-29"));
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.textContent).toContain("history.loading");
    await act(async () => {
      pending.get("2026-01-29")!.reject(new Error("load failed"));
    });
    expect(container.textContent).toContain("history.loadError");
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => finish("2026-01-30"));
    expect(container.textContent).toContain("history.loadError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

it("delays the loading notice on date changes in game details", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 1, 1, 12));
  mocks.invoke.mockImplementation((command: string, args?: { date: string | null }) => {
    if (command === "get_playtime_days") return Promise.resolve([day("2026-01-31")]);
    if (command === "get_playtime_settings")
      return Promise.resolve({ displayDays: false, displayFormat: "colon", activeOnly: false });
    if (command === "get_playtime_history")
      return args?.date ? new Promise(() => {}) : Promise.resolve({ date: "2026-02-01", activities: [] });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  try {
    await act(async () => root.render(<PlaytimeHistory gameId="game" saved={saved} />));
    const previous = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "2026-01-31",
    )!;
    await act(async () => {
      previous.click();
    });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(999);
    });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(container.textContent).toContain("history.loading");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});
