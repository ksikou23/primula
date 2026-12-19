// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import App from "../../src/App";
import type { GameDetails } from "../../src/features/games/GameDetailFeature";
import type { BrandSnapshot } from "../../src/features/brands/brands";
import { initializeGameData, disposeGameData, reloadGameData } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  refresh: vi.fn(),
  t: (key: string) => key,
  language: "en",
  updateError: false,
  pending: 0,
}));
beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  disposeGameData();
  mocks.updateError = false;
  mocks.pending = 0;
  mocks.language = "en";
  mocks.refresh.mockClear();
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: mocks.t, i18n: { language: mocks.language } }),
}));
vi.mock("@/components/ui/sidebar", () => ({
  SidebarProvider: ({ children }: { children: ReactNode }) => <>{children}</>,
  SidebarInset: ({ children }: { children: ReactNode }) => <>{children}</>,
}));
vi.mock("../../src/components/Sidebar", () => ({
  Sidebar: ({ onFeatureSelect }: { onFeatureSelect: (feature: string) => void }) => (
    <>
      <button onClick={() => onFeatureSelect("games")}>open games</button>
      <button onClick={() => onFeatureSelect("brands")}>open brands</button>
      <button onClick={() => onFeatureSelect("home")}>open home</button>
      <button onClick={() => onFeatureSelect("archive")}>open archive</button>
    </>
  ),
}));
vi.mock("../../src/features/playtime/PlaytimeNotifications", () => ({ PlaytimeNotifications: () => null }));
vi.mock("../../src/features/audio/AudioNotifications", () => ({ AudioNotifications: () => null }));
vi.mock("../../src/features/settings/SettingsNotifications", () => ({ SettingsNotifications: () => null }));
vi.mock("../../src/features/settings/remote/RemoteStartupNotification", () => ({
  RemoteStartupNotification: () => null,
}));
vi.mock("../../src/features/settings/general/ErogamescapeUpdateDialog", () => ({
  ErogamescapeUpdateDialog: () => null,
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({
    ready: true,
    starting: false,
    pending: mocks.pending,
    updateError: mocks.updateError,
    update: { status: "idle", generation: 0 },
  }),
  refreshErogamescapeUpdateStatus: mocks.refresh,
  dismissOperationError: vi.fn(),
  dismissUpdateError: vi.fn(),
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({
  useThumbnailCache: () => {},
  setVisibleThumbnailTargets: () => {},
}));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/games/runningGames", () => ({
  useRunningGames: () => ({ status: "loaded", gameIds: new Set() }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    playtime: { displayDays: false, displayFormat: "colon" },
    sandboxie: { enabled: true, archiveFolder: "C:\\Snapshots" },
  }),
  refreshSandboxieSettings: async () => true,
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div>cover</div> }));
vi.mock("../../src/features/games/GameSettings", () => ({
  GameSettings: ({ onBrandChange }: { onBrandChange: () => void }) => (
    <button onClick={onBrandChange}>change brand</button>
  ),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("../../src/features/games/GamesFeature", () => ({
  GamesFeature: ({
    gameIds,
    onOpenGame,
  }: {
    gameIds?: Set<string>;
    onOpenGame: (gameId: string, initialGame: GameDetails) => void;
  }) => (
    <div>
      {[...(gameIds ?? new Set(["game"]))].map((id) => (
        <button
          key={id}
          onClick={() =>
            onOpenGame(id, {
              title: "Game",
              executablePath: "game.exe",
              linkedId: 123,
            })
          }
        >
          {id}
        </button>
      ))}
    </div>
  ),
}));
vi.mock("../../src/features/featureRegistry", async () => {
  const { BrandsFeature } = await import("../../src/features/brands/BrandsFeature");
  const { GamesFeature } = await import("../../src/features/games/GamesFeature");
  const { ArchiveFeature } = await import("../../src/features/archive/ArchiveFeature");
  return {
    featureRegistry: [
      {
        id: "home",
        labelKey: "navigation.home",
        component: ({ onOpenGame }: { onOpenGame: (gameId: string, initialGame: GameDetails) => void }) => (
          <button
            onClick={() =>
              onOpenGame("game", {
                title: "Game",
                executablePath: "game.exe",
                linkedId: 123,
              })
            }
          >
            open game
          </button>
        ),
      },
      { id: "games", labelKey: "navigation.games", component: GamesFeature },
      { id: "brands", labelKey: "navigation.brands", component: BrandsFeature },
      { id: "archive", labelKey: "navigation.archive", component: ArchiveFeature },
    ],
  };
});

const games = [
  {
    gameId: "game",
    title: "Game",
    executablePath: "game.exe",
    linkedId: 123,
    furigana: null,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 0,
  },
];

it("polls status during a pending link even when no bulk update is running", async () => {
  mocks.pending = 1;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot") return gameDataFixture(games);
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    expect(mocks.refresh).toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps an update failure visible when navigating away", async () => {
  mocks.updateError = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot") return gameDataFixture(games);
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    expect(container.textContent).toContain("erogamescape.updateStatus.failed");
    const openGames = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "open games",
    )!;
    await act(async () => {
      openGames.click();
    });
    expect(container.textContent).toContain("erogamescape.updateStatus.failed");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("opens the games list at the top and restores its position when returning from details", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot") return gameDataFixture(games);
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.stubGlobal("scrollY", 500);
  const scrollTo = vi.mocked(window.scrollTo);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    scrollTo.mockImplementation(() => {
      expect(button("game")).toBeDefined();
    });
    await act(async () => {
      button("open games").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });

    vi.stubGlobal("scrollY", 420);
    await act(async () => {
      button("game").click();
    });
    vi.stubGlobal("scrollY", 30);
    await act(async () => {
      button("history.backTo").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 420, left: 0, behavior: "instant" });

    await act(async () => {
      button("open games").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });
    await act(async () => {
      button("open home").click();
    });
    await act(async () => {
      button("open games").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });
    vi.stubGlobal("scrollY", 200);
    await act(async () => {
      button("game").click();
    });
    await act(async () => {
      button("open games").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });
    expect(scrollTo).toHaveBeenCalledTimes(5);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("goes back and forth between a game's details and its box versions", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot") return gameDataFixture(games);
    if (command === "has_own_sandboxie_box") return true;
    if (command === "list_box_archive")
      return { games: [{ gameId: "game", boxName: "BoxA", title: null }], archivedGames: [], archiveError: null };
    if (command === "list_box_versions")
      return { boxName: "BoxA", gameIds: ["game"], present: true, current: null, snapshots: [] };
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text);
  const click = (text: string) => act(async () => button(text)!.click());
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    // From the details, however often, back leads to where they were opened.
    await click("open games");
    await click("game");
    for (let i = 0; i < 2; i++) {
      await click("games.boxSnapshots.title");
      expect(container.textContent).toContain("games.boxSnapshots.description");
      await click("archive.openDetails");
      expect(button("games.launchOrShowLabel")).toBeDefined();
    }
    await click("history.backTo");
    expect(button("game")).toBeDefined();

    // From the archive, back leads to the versions, and from there to its list.
    await click("open archive");
    await act(async () => container.querySelector<HTMLButtonElement>("li button")!.click());
    for (let i = 0; i < 2; i++) {
      await click("archive.openDetails");
      await click("games.boxSnapshots.title");
    }
    // The cover opens the details too.
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="games.openDetails"]')!.click());
    expect(button("games.launchOrShowLabel")).toBeDefined();
    await click("history.backTo");
    expect(container.textContent).toContain("games.boxSnapshots.description");
    await click("archive.back");
    expect(container.querySelector("li button")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("opens the brand list at the top from the sidebar and restores its position from a brand page", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return { title: "Game", executablePath: "game.exe", linkedId: 123 };
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_game_data_snapshot")
      return gameDataFixture(games, {
        brands: [{ kind: "local", id: "1", name: "Local Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.stubGlobal("scrollY", 500);
  const scrollTo = vi.mocked(window.scrollTo);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  const brandDetailButton = () => container.querySelector<HTMLButtonElement>('[aria-label="brands.openDetail"]')!;
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    scrollTo.mockImplementation(() => {
      expect(brandDetailButton()).toBeDefined();
    });
    await act(async () => {
      button("open brands").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });

    vi.stubGlobal("scrollY", 420);
    await act(async () => {
      brandDetailButton().click();
    });
    vi.stubGlobal("scrollY", 30);
    await act(async () => {
      button("brands.back").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 420, left: 0, behavior: "instant" });

    vi.stubGlobal("scrollY", 240);
    await act(async () => {
      brandDetailButton().click();
    });
    vi.stubGlobal("scrollY", 310);
    await act(async () => {
      button("game").click();
    });
    vi.stubGlobal("scrollY", 30);
    await act(async () => {
      button("history.backTo").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 310, left: 0, behavior: "instant" });
    await act(async () => {
      button("brands.back").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 240, left: 0, behavior: "instant" });

    await act(async () => {
      brandDetailButton().click();
    });
    await act(async () => {
      button("open brands").click();
    });
    expect(container.querySelector("h2")).toBeNull();
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });
    await act(async () => {
      button("open brands").click();
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, left: 0, behavior: "instant" });
    expect(scrollTo).toHaveBeenCalledTimes(6);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("opens details from the games list without fetching the shared data again", async () => {
  let brandRequests = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return { title: "Game", executablePath: "game.exe", linkedId: 123 };
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_game_data_snapshot") {
      brandRequests += 1;
      if (brandRequests === 3) return new Promise(() => {});
      return gameDataFixture(games, {
        brands: [{ kind: "local", id: "1", name: "Local Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
      });
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    await act(async () => {
      button("open games").click();
    });
    await act(async () => {
      button("game").click();
    });
    expect(brandRequests).toBe(1);
    expect(button("Local Brand")).toBeDefined();
    expect(container.textContent).not.toContain("brands.loading");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("opens details from home using the same loaded brand", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return { title: "Game", executablePath: "game.exe", linkedId: 123 };
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_game_data_snapshot")
      return gameDataFixture(games, {
        brands: [{ kind: "local", id: "1", name: "Local Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    const open = Array.from(container.querySelectorAll("button")).find((item) => item.textContent === "open game")!;
    await act(async () => {
      open.click();
    });
    expect(container.textContent).not.toContain("brands.loading");
    expect(container.textContent).toContain("Local Brand");
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "get_game_data_snapshot")).toHaveLength(1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("searches across screens and opens game and brand details", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return { title: "Game", executablePath: "game.exe", linkedId: 123 };
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_game_data_snapshot")
      return gameDataFixture(games, {
        brands: [{ kind: "local", id: "1", name: "Local Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  const input = () => container.querySelector<HTMLInputElement>("#global-search")!;
  const search = async (value: string) => {
    const searchInput = input();
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      setter?.call(searchInput, value);
      searchInput.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      await Promise.resolve();
    });
  };
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    await search("Local Brand");
    const brandOption = container.querySelector<HTMLButtonElement>('[role="option"]')!;
    expect(brandOption.textContent).toContain("Local Brand");
    await act(async () => {
      brandOption.click();
    });
    expect(input().value).toBe("");
    expect(document.activeElement).not.toBe(input());
    expect(container.querySelector("h2")?.textContent).toBe("Local Brand");
    await act(async () => {
      button("brands.back").click();
    });
    expect(container.querySelector('[aria-label="brands.openDetail"]')).not.toBeNull();

    await search("Game");
    const gameOption = container.querySelector<HTMLButtonElement>('[role="option"]')!;
    expect(gameOption.textContent).toContain("Game");
    await act(async () => {
      input().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
    expect(input().value).toBe("");
    expect(document.activeElement).not.toBe(input());
    expect(button("history.backTo")).toBeDefined();
    await act(async () => {
      button("history.backTo").click();
    });
    expect(container.querySelector('[aria-label="brands.openDetail"]')).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it.each(["pending", "failed"])(
  "retains the newest shared brand across navigation during a %s refresh",
  async (prefetch) => {
    const brands: BrandSnapshot = {
      brands: [
        { kind: "local", id: "1", name: "Old Brand", furigana: null },
        { kind: "local", id: "2", name: "New Brand", furigana: null },
      ],
      games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
    };
    let brandRequests = 0;
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "set_tray_menu_text") return;
      if (command === "get_game") return { title: "Game", executablePath: "game.exe", linkedId: 123 };
      if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
      if (command === "set_game_brand") {
        brands.games[0] = {
          gameId: "game",
          selection: { kind: "local", id: "2" },
          effective: { kind: "local", id: "2" },
        };
        return;
      }
      if (command === "get_game_data_snapshot") {
        brandRequests += 1;
        if (brandRequests === 3) {
          if (prefetch === "failed") throw new Error("prefetch failed");
          return new Promise(() => {});
        }
        return gameDataFixture(games, structuredClone(brands));
      }
      throw new Error(`Unexpected command: ${command}`);
    });
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const button = (text: string, parent: ParentNode = container) =>
      Array.from(parent.querySelectorAll("button")).find((item) => item.textContent === text)!;
    try {
      await initializeGameData();
      await act(async () => root.render(<App />));
      await act(async () => {
        button("open game").click();
      });
      expect(button("Old Brand")).toBeDefined();
      await act(async () => {
        button("change brand").click();
      });
      await act(async () => {
        button("New Brand", document.querySelector('[role="dialog"]')!).click();
      });
      expect(button("New Brand")).toBeDefined();
      await act(async () => {
        void reloadGameData();
      });
      await act(async () => {
        button("history.backTo").click();
      });
      await act(async () => {
        button("open game").click();
      });
      expect(brandRequests).toBe(3);
      expect(container.textContent).not.toContain("brands.loading");
      expect(button("Old Brand")).toBeUndefined();
      expect(button("New Brand")).toBeDefined();
    } finally {
      await act(async () => root.unmount());
      container.remove();
      mocks.invoke.mockReset();
      log.mockRestore();
    }
  },
);

it("opens the selected brand's game list from a game detail", async () => {
  const game = { title: "Game", executablePath: "game.exe", linkedId: 123 };
  let brandRequests = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return game;
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_game_data_snapshot") {
      brandRequests += 1;
      if (brandRequests === 2) return new Promise(() => {});
      return gameDataFixture(games, {
        brands: [{ kind: "erogamescape", id: "10", name: "Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "10" } }],
      });
    }
    if (command === "list_games") return [{ gameId: "game", ...game }];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  const brandDetailButton = () => container.querySelector<HTMLButtonElement>('[aria-label="brands.openDetail"]')!;
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    await act(async () => {
      button("open game").click();
    });
    expect(brandRequests).toBe(1);
    expect(container.textContent).not.toContain("brands.loading");
    expect(button("Brand")).toBeDefined();
    await act(async () => {
      button("Brand").click();
    });
    expect(container.querySelector("h2")?.textContent).toBe("Brand");
    expect(button("game")).toBeDefined();
    await act(async () => {
      button("game").click();
    });
    await act(async () => {
      button("history.backTo").click();
    });
    expect(container.querySelector("h2")?.textContent).toBe("Brand");
    expect(button("game")).toBeDefined();
    await act(async () => {
      button("brands.back").click();
    });
    expect(brandDetailButton()).toBeDefined();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("sorts brands by game count and switches the sort direction", async () => {
  mocks.language = "ja";
  const sortGames = [
    {
      ...games[0],
      gameId: "game-1",
      title: "Game 1",
      executablePath: "game-1.exe",
      releaseDate: "2021-01-01",
      lastPlayedAt: "2026-01-01T00:00:00.000Z",
      totalPlaytimeSeconds: 3600,
    },
    {
      ...games[0],
      gameId: "game-2",
      title: "Game 2",
      executablePath: "game-2.exe",
      releaseDate: "2024-01-01",
      lastPlayedAt: "2026-02-01T00:00:00.000Z",
      totalPlaytimeSeconds: 7200,
    },
    {
      ...games[0],
      gameId: "game-3",
      title: "Game 3",
      executablePath: "game-3.exe",
      releaseDate: "2025-01-01",
      lastPlayedAt: "2026-03-01T00:00:00.000Z",
      totalPlaytimeSeconds: 10800,
    },
  ];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot")
      return gameDataFixture(sortGames, {
        brands: [
          { kind: "local", id: "1", name: "Acme", furigana: "ゼニス" },
          { kind: "local", id: "2", name: "Zenith", furigana: "アクメ" },
        ],
        games: [
          { gameId: "game-1", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } },
          { gameId: "game-2", selection: { kind: "local", id: "2" }, effective: { kind: "local", id: "2" } },
          { gameId: "game-3", selection: { kind: "local", id: "2" }, effective: { kind: "local", id: "2" } },
        ],
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  const listedBrands = () =>
    Array.from(container.querySelector("ul")!.children).map(
      (item) => item.querySelector("span.text-base")?.textContent,
    );
  const chooseSort = async (value: string) => {
    await act(async () => {
      container.querySelector<HTMLButtonElement>("#brands-sort")!.click();
    });
    const option = Array.from(document.querySelectorAll('[role="option"]')).find(
      (item) => item.textContent === `brands.sort.${value}`,
    ) as HTMLElement;
    await act(async () => {
      option.click();
    });
  };
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    await act(async () => {
      button("open brands").click();
    });
    expect(container.querySelector("#brands-sort")?.textContent).toBe("brands.sort.games");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);
    expect(container.textContent).toContain("1:00");
    expect(container.textContent).toContain("5:00");
    const firstBrandCard = container.querySelector("ul > li")!.textContent!;
    expect(firstBrandCard.indexOf("brands.gamesCount")).toBeLessThan(firstBrandCard.indexOf("brands.totalPlaytime"));
    expect(firstBrandCard.indexOf("brands.totalPlaytime")).toBeLessThan(firstBrandCard.indexOf("brands.local"));

    await chooseSort("games");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);

    const reverse = container.querySelector<HTMLButtonElement>('[aria-label="brands.sort.switchToAscending"]')!;
    await act(async () => {
      reverse.click();
    });
    expect(listedBrands()).toEqual(["Acme", "Zenith"]);

    await chooseSort("recentlyPlayed");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);
    await chooseSort("releaseDate");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);
    await chooseSort("playtime");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);
    await chooseSort("furigana");
    expect(listedBrands()).toEqual(["Zenith", "Acme"]);
    await chooseSort("title");
    expect(listedBrands()).toEqual(["Acme", "Zenith"]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});

it("shows local brand edit and delete controls on the brand detail screen", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game_data_snapshot")
      return gameDataFixture(games, {
        brands: [{ kind: "local", id: "1", name: "Local Brand", furigana: null }],
        games: [{ gameId: "game", selection: { kind: "local", id: "1" }, effective: { kind: "local", id: "1" } }],
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  const brandDetailButton = () => container.querySelector<HTMLButtonElement>('[aria-label="brands.openDetail"]')!;
  try {
    await initializeGameData();
    await act(async () => root.render(<App />));
    await act(async () => {
      button("open brands").click();
    });
    expect(container.querySelector('[aria-label="brands.edit"]')).toBeNull();
    expect(container.querySelector('[aria-label="brands.delete"]')).toBeNull();

    await act(async () => {
      brandDetailButton().click();
    });
    const edit = container.querySelector<HTMLButtonElement>('[aria-label="brands.edit"]')!;
    const remove = container.querySelector<HTMLButtonElement>('[aria-label="brands.delete"]')!;
    expect(edit).toBeDefined();
    expect(remove).toBeDefined();

    await act(async () => {
      edit.click();
    });
    expect(document.body.textContent).toContain("brands.editTitle");
    const cancel = Array.from(document.body.querySelectorAll("button")).find(
      (item) => item.textContent === "common.cancel",
    )!;
    await act(async () => {
      cancel.click();
    });
    await act(async () => {
      remove.click();
    });
    expect(document.body.textContent).toContain("brands.deleteTitle");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
  }
});
