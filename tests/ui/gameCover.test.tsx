// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../src/components/ui/tooltip";
import { GameCover } from "../../src/features/games/GameCover";
import { GameDetailFeature } from "../../src/features/games/GameDetailFeature";
import type { RunningGamesStatus } from "../../src/features/games/runningGames";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string) => key,
  watchRunningGames: vi.fn<(onChange: (status: RunningGamesStatus) => void) => () => void>(() => () => {}),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div data-testid="thumbnail">cover</div> }));
vi.mock("../../src/features/games/ErogamescapeLink", () => ({ ErogamescapeLink: () => null }));
vi.mock("../../src/features/games/GameSettings", () => ({ GameSettings: () => null }));
vi.mock("../../src/features/games/GameMetadata", () => ({ GameMetadata: () => null }));
vi.mock("../../src/features/games/runningGames", () => ({ watchRunningGames: mocks.watchRunningGames }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: false, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("../../src/features/playtime/usePlaytimeSaved", () => ({
  usePlaytimeSaved: () => ({ initialized: false, error: false, revision: 0 }),
}));

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

it("launches without opening details, prevents repeated clicks, and shows failure", async () => {
  let reject!: (reason: string) => void;
  mocks.invoke.mockReturnValue(new Promise((_, fail) => { reject = fail; }));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onOpen = vi.fn();
  try {
    await act(async () => root.render(<GameCover gameId="game-1" title="Game" revision="0" onOpen={onOpen} />));
    const launch = container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!;
    expect(launch.title).toBe("games.launchOrShowLabel");
    await act(async () => { launch.click(); launch.click(); });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "game-1" });
    expect(onOpen).not.toHaveBeenCalled();
    expect(launch.disabled).toBe(true);
    await act(async () => { reject("focus_error"); });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("games.focusError");
    expect(launch.disabled).toBe(false);
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="games.openDetails"]')!.click(); });
    expect(onOpen).toHaveBeenCalledTimes(1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
});

it("shows a labeled launch button outside the detail thumbnail and reports failures", async () => {
  mocks.invoke.mockRejectedValue("focus_error");
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game-1"
      initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null }}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    const launch = Array.from(container.querySelectorAll("button"))
      .find((button) => button.textContent?.includes("games.launchOrShowLabel"));
    expect(launch).toBeDefined();
    expect(container.querySelector('[data-testid="thumbnail"]')!.contains(launch!)).toBe(false);
    await act(async () => { launch!.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "game-1" });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("games.focusError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
});

it("updates the detail thumbnail badge only for the confirmed running game", async () => {
  let update!: (status: RunningGamesStatus) => void;
  const stop = vi.fn();
  mocks.watchRunningGames.mockImplementation((onChange) => { update = onChange; return stop; });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game-1"
      initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null }}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    const badge = () => container.textContent?.includes("games.running");
    expect(badge()).toBe(false);
    await act(async () => update({ status: "loaded", gameIds: new Set(["game-2"]) }));
    expect(badge()).toBe(false);
    await act(async () => update({ status: "loaded", gameIds: new Set(["game-1"]) }));
    expect(badge()).toBe(true);
    expect(container.querySelector('[data-testid="thumbnail"]')?.parentElement?.textContent).toContain("games.running");
    await act(async () => update({ status: "error" }));
    expect(badge()).toBe(false);
    await act(async () => update({ status: "loaded", gameIds: new Set(["game-1"]) }));
    expect(badge()).toBe(true);
    await act(async () => update({ status: "loaded", gameIds: new Set() }));
    expect(badge()).toBe(false);
  } finally {
    await act(async () => root.unmount());
    expect(stop).toHaveBeenCalledOnce();
    container.remove();
    mocks.watchRunningGames.mockReset().mockImplementation(() => () => {});
  }
});

it.each([true, false])("uses initial running state %s until the first update", async (initialRunning) => {
  let update!: (status: RunningGamesStatus) => void;
  mocks.watchRunningGames.mockImplementation((onChange) => { update = onChange; return () => {}; });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game-1"
      initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null, initialRunning }}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    const badge = () => container.textContent?.includes("games.running");
    expect(badge()).toBe(initialRunning);
    await act(async () => update({ status: "loaded", gameIds: new Set(initialRunning ? [] : ["game-1"]) }));
    expect(badge()).toBe(!initialRunning);
    await act(async () => update({ status: "error" }));
    expect(badge()).toBe(false);
    await act(async () => update({ status: "loading" }));
    expect(badge()).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.watchRunningGames.mockReset().mockImplementation(() => () => {});
  }
});

it("shows the full title on hover or keyboard focus only when truncated", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let measureTitle!: () => void;
  vi.stubGlobal("ResizeObserver", class {
    constructor(private callback: ResizeObserverCallback) {}
    observe(target: Element) {
      if (target.tagName === "H1" && !measureTitle) measureTitle = () => this.callback([], this);
    }
    unobserve() {}
    disconnect() {}
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const title = "A long game title";
  try {
    await act(async () => root.render(<TooltipProvider><GameDetailFeature gameId="game-1"
      initialGame={{ title, executablePath: "C:\\game.exe", linkedId: null }}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} /></TooltipProvider>));
    const heading = container.querySelector("h1")!;
    Object.defineProperty(heading, "clientHeight", { configurable: true, value: 64 });
    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 64 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(-1);
    await act(async () => { heading.dispatchEvent(new MouseEvent("mouseenter")); });
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
    await act(async () => { heading.dispatchEvent(new MouseEvent("mouseleave")); });

    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 96 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(0);
    await act(async () => { heading.dispatchEvent(new MouseEvent("mouseenter")); });
    expect(document.querySelector('[data-slot="tooltip-content"]')?.textContent).toBe(title);
    await act(async () => { heading.dispatchEvent(new MouseEvent("mouseleave")); });
    expect(document.querySelector('[data-slot="tooltip-content"]:not([data-closed])')).toBeNull();
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
      heading.focus();
    });
    expect(document.activeElement).toBe(heading);
    expect(document.querySelector('[data-slot="tooltip-content"]:not([data-closed])')?.textContent).toBe(title);
    await act(async () => { heading.blur(); });
    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 64 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(-1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
