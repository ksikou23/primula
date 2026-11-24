// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { PlaytimeHistory } from "../../src/features/playtime/PlaytimeHistory";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistoryDateSelector", () => ({
  PlaytimeHistoryDateSelector: ({ dates, onSelectDate }: { dates: string[]; onSelectDate: (date: string) => void }) =>
    <div>{dates.map((date) => <button key={date} onClick={() => onSelectDate(date)}>{date}</button>)}</div>,
}));
it("delays the loading notice on date changes and resets it for each request", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 1, 1, 12));
  vi.spyOn(console, "error").mockImplementation(() => {});
  const pending = new Map<string, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  mocks.invoke.mockImplementation((command: string, args?: { date: string | null }) => {
    if (command === "get_playtime_history_dates") return Promise.resolve(["2026-01-29", "2026-01-30", "2026-01-31"]);
    if (command === "get_playtime_settings") return Promise.resolve({ displayDays: false, displayFormat: "colon" });
    if (command === "get_playtime_history") return new Promise((resolve, reject) => {
      pending.set(args?.date ?? "initial", { resolve, reject });
    });

    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  const select = (date: string) => Array.from(container.querySelectorAll("button")).find((button) => button.textContent === date)!.click();
  const finish = (date: string, key = date) => pending.get(key)!.resolve({
    date, activities: [{ gameId: "game", title: `Activity ${date}`, playtimeSeconds: 1, activityMinutes: Array(180).fill(0) }],
  });
  try {
    await act(async () => root.render(<PlaytimeHistory saved={saved} />));
    expect(container.textContent).toContain("history.loading");
    await act(async () => finish("2026-02-01", "initial"));

    const chart = container.querySelector<HTMLElement>('[aria-label="history.chart"]')!;
    const axis = chart.querySelector<HTMLElement>(".relative")!;
    Object.defineProperty(chart, "clientWidth", { configurable: true, value: 600 });
    vi.spyOn(axis, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 600, 24));
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="history.zoomIn"]')!.click(); });
    expect(container.textContent).toContain("2×");
    const dateButton = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "2026-01-31")!;
    const dateParent = dateButton.parentElement;
    await act(async () => { dateButton.focus(); });
    await act(async () => select("2026-01-31"));
    expect(container.contains(dateButton)).toBe(true);
    expect(dateButton.parentElement).toBe(dateParent);
    expect(document.activeElement).toBe(dateButton);
    expect(container.textContent).not.toContain("history.loading");
    expect(container.textContent).not.toContain("Activity 2026-02-01");
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    await act(async () => root.render(<PlaytimeHistory saved={{ ...saved, revision: 1, resyncRevision: 1 }} />));
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => { await vi.advanceTimersByTimeAsync(999); });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => finish("2026-01-31"));
    expect(container.contains(dateButton)).toBe(true);
    expect(dateButton.parentElement).toBe(dateParent);
    expect(document.activeElement).toBe(dateButton);
    expect(container.textContent).toContain("1×");
    expect(container.textContent).toContain("Activity 2026-01-31");

    await act(async () => select("2026-01-30"));
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(container.textContent).toContain("history.loading");
    await act(async () => select("2026-01-29"));
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(container.textContent).toContain("history.loading");
    await act(async () => { pending.get("2026-01-29")!.reject(new Error("load failed")); });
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
    if (command === "get_playtime_history_dates") return Promise.resolve(["2026-01-31"]);
    if (command === "get_playtime_settings") return Promise.resolve({ displayDays: false, displayFormat: "colon" });
    if (command === "get_playtime_history") return args?.date
      ? new Promise(() => {})
      : Promise.resolve({ date: "2026-02-01", activities: [] });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const saved = { initialized: true, error: false, revision: 0, dateRevisions: {}, resyncRevision: 0 };
  try {
    await act(async () => root.render(<PlaytimeHistory gameId="game" saved={saved} />));
    const previous = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "2026-01-31")!;
    await act(async () => { previous.click(); });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => { await vi.advanceTimersByTimeAsync(999); });
    expect(container.textContent).not.toContain("history.loading");
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(container.textContent).toContain("history.loading");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});
