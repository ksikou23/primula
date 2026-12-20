// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { PeriodReview } from "../../src/features/playtime/PeriodReview";
import { periodParts, periodRange, type ReviewPeriod } from "../../src/features/playtime/period";
import type { PlaytimeSettings } from "../../src/features/playtime/playtime";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string, values?: { time?: string; count?: number }) => `${key}${values?.time ?? values?.count ?? ""}`,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t, i18n: { language: "en" } }) }));
vi.mock("../../src/features/games/useGameTitle", () => ({
  useGameTitle: () => (_: string, title: string | null) => title,
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => null }));

const settings: PlaytimeSettings = { activeOnly: false, displayDays: false, displayFormat: "colon" };
let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let shown: ReviewPeriod;
const openGame = vi.fn();

function Review({ initial, revision = 0 }: { initial: ReviewPeriod; revision?: number }) {
  const [period, setPeriod] = useState(initial);
  shown = period;
  return (
    <TooltipProvider>
      {period.unit !== "day" && (
        <PeriodReview
          unit={period.unit}
          date={period.date}
          savedRevision={revision}
          settings={settings}
          onChange={setPeriod}
          onOpenGame={openGame}
        />
      )}
    </TooltipProvider>
  );
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 2, 18, 12) });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  mocks.invoke.mockImplementation(async (command: string, args: { from: string }) => {
    if (command === "get_playtime_days")
      return [
        { date: "2025-12-31", playtimeSeconds: 3600 },
        { date: "2026-01-05", playtimeSeconds: 7200 },
        { date: "2026-01-20", playtimeSeconds: 3600 },
        { date: "2026-03-17", playtimeSeconds: 1800 },
      ];
    if (command === "get_playtime_totals")
      return args.from === "2026-01-01"
        ? [
            { gameId: "a", title: "ゲームA", playtimeSeconds: 7200, days: 1 },
            { gameId: "b", title: "ゲームB", playtimeSeconds: 3600, days: 1 },
          ]
        : [];
    throw new Error(`Unexpected command: ${command}`);
  });
});
afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  mocks.invoke.mockReset();
  openGame.mockReset();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const button = (label: string) =>
  Array.from(container.querySelectorAll("button")).find((item) => item.getAttribute("aria-label")?.startsWith(label))!;
const render = (initial: ReviewPeriod, revision?: number) =>
  act(async () => root.render(<Review initial={initial} revision={revision} />));

it("holds the whole week, month or year of a date", () => {
  expect(periodRange("week", "2026-01-01")).toEqual({ from: "2025-12-28", to: "2026-01-03" });
  expect(periodRange("month", "2028-02-10")).toEqual({ from: "2028-02-01", to: "2028-02-29" });
  expect(periodRange("year", "2026-03-18")).toEqual({ from: "2026-01-01", to: "2026-12-31" });
  expect(periodParts("week", periodRange("week", "2026-01-01"))).toHaveLength(7);
  expect(periodParts("month", periodRange("month", "2028-02-10"))).toHaveLength(29);
  expect(periodParts("year", periodRange("year", "2026-03-18")).slice(-1)).toEqual(["2026-12-01"]);
});

it("goes from a year to a month to a day by its bars", async () => {
  await render({ unit: "year", date: "2026-03-18" });
  expect(container.textContent).toContain("history.periodTotal3:30");
  expect(container.textContent).toContain("history.daysPlayed3");
  expect(button("February").disabled).toBe(true);

  await act(async () => button("January 2026 3:00").click());
  expect(shown).toEqual({ unit: "month", date: "2026-01-01" });
  expect(Array.from(container.querySelectorAll("ol li"), (item) => item.textContent)).toEqual([
    "ゲームA2:00history.daysPlayed1",
    "ゲームB1:00history.daysPlayed1",
  ]);
  await act(async () => button("games.openDetails").click());
  expect(openGame).toHaveBeenCalledWith("a");

  await act(async () => button("Mon, 1/5 2:00").click());
  expect(shown).toEqual({ unit: "day", date: "2026-01-05" });
});

it("skips periods without records and goes no further than today", async () => {
  await render({ unit: "month", date: "2026-03-18" });
  expect(button("history.nextPeriod").disabled).toBe(true);
  await act(async () => button("history.previousPeriod").click());
  expect(shown.date).toBe("2026-01-20");
  await act(async () => button("history.previousPeriod").click());
  expect(shown.date).toBe("2025-12-31");
  expect(button("history.previousPeriod").disabled).toBe(true);
  await act(async () => button("history.nextPeriod").click());
  expect(shown.date).toBe("2026-01-05");
});

it("tells about an empty period and recovers from an error when playtime is saved", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockRejectedValue("database_error");
  await render({ unit: "week", date: "2026-03-18" });
  expect(container.querySelector('[role="alert"]')?.textContent).toBe("history.loadError");
  mocks.invoke.mockResolvedValue([]);
  await render({ unit: "week", date: "2026-03-18" }, 1);
  expect(container.querySelector('[role="alert"]')).toBeNull();
  expect(container.textContent).toContain("history.periodEmpty");
});
