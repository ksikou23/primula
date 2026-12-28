// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../src/components/ui/tooltip";
import { BoxSyncDialog } from "../../src/features/games/BoxSyncDialog";
import type { BoxSync } from "../../src/features/games/boxSync";
import { GameCover } from "../../src/features/games/GameCover";
import { GameDetailFeature } from "../../src/features/games/GameDetailFeature";
import type { RunningGamesStatus } from "../../src/features/games/runningGames";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string) => key,
  initialRunning: { status: "loading" } as RunningGamesStatus,
  updateRunning: (_status: RunningGamesStatus) => {},
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t, i18n: { language: "en" } }) }));
vi.mock("../../src/features/games/GameThumbnail", () => ({
  GameThumbnail: ({ deferUntilVisible }: { deferUntilVisible?: boolean }) => (
    <div data-testid="thumbnail" data-deferred={deferUntilVisible}>
      cover
    </div>
  ),
}));
vi.mock("../../src/features/games/ErogamescapeLink", () => ({ ErogamescapeLink: () => null }));
vi.mock("../../src/features/games/GameSettings", () => ({ GameSettings: () => null }));
vi.mock("../../src/features/games/GameMetadata", () => ({ GameMetadata: () => null }));
vi.mock("../../src/features/games/runningGames", async () => {
  const { useState } = await vi.importActual<typeof import("react")>("react");
  return {
    useRunningGames: () => {
      const [status, update] = useState<RunningGamesStatus>(mocks.initialRunning);
      mocks.updateRunning = update;
      return status;
    },
  };
});
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ playtime: { displayDays: false, displayFormat: "colon" } }),
}));
vi.mock("../../src/gameData", () => ({ useGameData: () => ({ data: null, error: null }) }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: false, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
  mocks.initialRunning = { status: "loading" };
});

it("launches without opening details, prevents repeated clicks, and shows failure", async () => {
  let reject!: (reason: string) => void;
  const launching = new Promise((_, fail) => {
    reject = fail;
  });
  mocks.invoke.mockImplementation(async (command: string) => (command === "launch_game" ? launching : null));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onOpen = vi.fn();
  try {
    await act(async () => root.render(<GameCover gameId="game-1" title="Game" revision="0" onOpen={onOpen} />));
    expect(container.querySelector('[data-testid="thumbnail"]')?.getAttribute("data-deferred")).toBe("true");
    const launch = container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!;
    expect(launch.title).toBe("games.launchOrShowLabel");
    await act(async () => {
      launch.click();
      launch.click();
    });
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "launch_game")).toHaveLength(1);
    expect(mocks.invoke).toHaveBeenCalledWith("check_box_sync", { gameId: "game-1" });
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "game-1" });
    expect(onOpen).not.toHaveBeenCalled();
    expect(launch.disabled).toBe(true);
    await act(async () => {
      reject("focus_error");
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("games.focusError");
    expect(launch.disabled).toBe(false);
    await act(async () => {
      container.querySelector<HTMLButtonElement>('[aria-label="games.openDetails"]')!.click();
    });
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
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game-1"
          initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null }}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    const launch = Array.from(container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes("games.launchOrShowLabel"),
    );
    expect(launch).toBeDefined();
    expect(container.querySelector('[data-testid="thumbnail"]')!.contains(launch!)).toBe(false);
    await act(async () => {
      launch!.click();
    });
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
  const update = (status: RunningGamesStatus) => mocks.updateRunning(status);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game-1"
          initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null }}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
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
    container.remove();
  }
});

it.each([true, false])("uses shared running state instead of a stale initial state %s", async (initialRunning) => {
  const update = (status: RunningGamesStatus) => mocks.updateRunning(status);
  mocks.initialRunning = { status: "loaded", gameIds: new Set(initialRunning ? [] : ["game-1"]) };
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game-1"
          initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null, initialRunning }}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    const badge = () => container.textContent?.includes("games.running");
    expect(badge()).toBe(!initialRunning);
    await act(async () => update({ status: "loaded", gameIds: new Set(initialRunning ? ["game-1"] : []) }));
    expect(badge()).toBe(initialRunning);
    await act(async () => update({ status: "error" }));
    expect(badge()).toBe(false);
    await act(async () => update({ status: "loading" }));
    expect(badge()).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the full title on hover or keyboard focus only when truncated", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let measureTitle!: () => void;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private callback: ResizeObserverCallback) {}
      observe(target: Element) {
        if (target.tagName === "H1" && !measureTitle) measureTitle = () => this.callback([], this);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const title = "A long game title";
  try {
    await act(async () =>
      root.render(
        <TooltipProvider>
          <GameDetailFeature
            gameId="game-1"
            initialGame={{ title, executablePath: "C:\\game.exe", linkedId: null }}
            backLabel="Back"
            onBack={() => {}}
            onOpenBrand={() => {}}
            onOpenSnapshots={() => {}}
          />
        </TooltipProvider>,
      ),
    );
    const heading = container.querySelector("h1")!;
    Object.defineProperty(heading, "clientHeight", { configurable: true, value: 64 });
    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 64 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(-1);
    await act(async () => {
      heading.dispatchEvent(new MouseEvent("mouseenter"));
    });
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
    await act(async () => {
      heading.dispatchEvent(new MouseEvent("mouseleave"));
    });

    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 96 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(0);
    await act(async () => {
      heading.dispatchEvent(new MouseEvent("mouseenter"));
    });
    expect(document.querySelector('[data-slot="tooltip-content"]')?.textContent).toBe(title);
    await act(async () => {
      heading.dispatchEvent(new MouseEvent("mouseleave"));
    });
    expect(document.querySelector('[data-slot="tooltip-content"]:not([data-closed])')).toBeNull();
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
      heading.focus();
    });
    expect(document.activeElement).toBe(heading);
    expect(document.querySelector('[data-slot="tooltip-content"]:not([data-closed])')?.textContent).toBe(title);
    await act(async () => {
      heading.blur();
    });
    Object.defineProperty(heading, "scrollHeight", { configurable: true, value: 64 });
    await act(async () => measureTitle());
    expect(heading.tabIndex).toBe(-1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("waits for the Sandboxie support reminder to close and launches again", async () => {
  vi.useFakeTimers();
  let reminderOpen = true;
  let launches = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "is_sandboxie_reminder_open") return reminderOpen;
    if (command !== "launch_game") return null;
    launches++;
    if (launches === 1) throw "sandboxie_reminder";
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameCover gameId="game-1" title="Game" revision="0" />));
    const launch = container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!;
    await act(async () => launch.click());
    expect(container.querySelector('[role="status"]')?.textContent).toBe("games.sandboxieReminder");
    expect(launch.disabled).toBe(true);
    await act(async () => vi.advanceTimersByTimeAsync(1_000));
    expect(launches).toBe(1);
    reminderOpen = false;
    await act(async () => vi.advanceTimersByTimeAsync(500));
    expect(launches).toBe(2);
    expect(container.querySelector('[role="status"]')).toBeNull();
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(launch.disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
    mocks.invoke.mockReset();
  }
});

const version = (id: string, label: string, computer: string) => ({
  id,
  label,
  createdAt: "2026-01-01T00:00:00Z",
  size: 1,
  computer,
});

function boxSync(fastForward: boolean): BoxSync {
  const root = version("root", "Start", "PC-A");
  const current = { ...version("current", "Here", "PC-A"), parent: "root" };
  const newer = { ...version("newer", "There", "PC-B"), parent: "root" };
  return { boxName: "BoxA", current, newer, fastForward, changed: !fastForward, snapshots: [newer, current, root] };
}

async function launchWithSync(sync: BoxSync, choose?: string[], answer = "games.boxSnapshots.syncLaunch") {
  mocks.invoke.mockImplementation(async (command: string) => (command === "check_box_sync" ? sync : null));
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(
        <>
          <GameCover gameId="game-1" title="Game" revision="0" onOpen={() => {}} />
          <BoxSyncDialog />
        </>,
      ),
    );
    await act(async () => {
      container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!.click();
    });
    if (choose) {
      // The tree shows both versions and the one they went on from.
      const rows = Array.from(document.body.querySelectorAll("li")).map((row) => row.textContent);
      expect(rows).toHaveLength(3);
      expect(rows[0]).toContain("There");
      expect(rows[0]).toContain("games.boxSnapshots.syncNewer");
      expect(rows[1]).toContain("Here");
      expect(rows[1]).toContain("games.boxSnapshots.syncCurrent");
      expect(rows[1]).toContain("games.boxSnapshots.changed");
      expect(rows[2]).toContain("Start");
      expect(mocks.invoke.mock.calls.some(([command]) => command === "launch_game")).toBe(false);
      for (const id of choose) {
        await act(async () => {
          document.querySelector<HTMLInputElement>(`input[type="radio"][value="${id}"]`)!.click();
        });
      }
      const button = Array.from(document.body.querySelectorAll("button")).find(
        (candidate) => candidate.textContent === answer,
      );
      await act(async () => {
        button!.click();
      });
    }
    return mocks.invoke.mock.calls.filter(([command]) => command !== "check_box_sync");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
}

it("brings the box up to a newer version that follows its own before launching", async () => {
  expect(await launchWithSync(boxSync(true))).toEqual([
    ["sync_box", { gameId: "game-1", snapshotId: "newer" }],
    ["launch_game", { gameId: "game-1" }],
  ]);
});

it("asks which version to launch from when the box went on separately on two PCs", async () => {
  const launched = ["launch_game", { gameId: "game-1" }];
  // This PC's version is chosen until another one is.
  expect(await launchWithSync(boxSync(false), [])).toEqual([
    ["sync_box", { gameId: "game-1", snapshotId: null }],
    launched,
  ]);
  expect(await launchWithSync(boxSync(false), ["newer"])).toEqual([
    ["sync_box", { gameId: "game-1", snapshotId: "newer" }],
    launched,
  ]);
  // One from before the two went on separately.
  expect(await launchWithSync(boxSync(false), ["root"])).toEqual([
    ["sync_box", { gameId: "game-1", snapshotId: "root" }],
    launched,
  ]);
  expect(await launchWithSync(boxSync(false), ["root"], "common.cancel")).toEqual([]);
});
