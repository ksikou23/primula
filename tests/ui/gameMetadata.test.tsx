// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GameDetailFeature } from "../../src/features/games/GameDetailFeature";
import type { BrandSnapshot } from "../../src/features/brands/brands";
import { initializeGameData, disposeGameData, refreshGameData, getGameDataState } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openUrl: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ saving: {}, playtime: { displayDays: false, displayFormat: "colon" } }),
  isSettingSaving: () => false,
  trackSettingsSave: vi.fn(),
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div>cover</div> }));
vi.mock("../../src/features/games/runningGames", () => ({
  useRunningGames: () => ({ status: "loaded", gameIds: new Set() }),
}));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({ update: { status: "idle", generation: 0 } }),
  trackErogamescapeOperation: (action: () => Promise<unknown>) => action(),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));

const game = { title: "Game Title", executablePath: "C:\\game.exe", linkedId: 123 };
const games = [
  { gameId: "game", ...game, furigana: null, releaseDate: null, lastPlayedAt: null, totalPlaytimeSeconds: 60 },
];
const snapshot = (): BrandSnapshot => ({
  brands: [
    { kind: "erogamescape", id: "10", name: "Remote Brand", furigana: null },
    { kind: "local", id: "local-1", name: "Local Brand", furigana: null },
  ],
  games: [{ gameId: "game", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "10" } }],
});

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
  disposeGameData();
  vi.unstubAllGlobals();
  mocks.invoke.mockReset();
  mocks.openUrl.mockReset();
  vi.restoreAllMocks();
});

it("shows the brand, then the game and brand links", async () => {
  const brands = snapshot();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game") return game;
    if (command === "get_game_data_snapshot") return gameDataFixture(games, brands);
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game Title" };
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return [];
    if (command === "get_background_mute_settings") return { delaySeconds: 0 };
    throw new Error(`Unexpected command: ${command}`);
  });
  mocks.openUrl.mockResolvedValue(undefined);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openBrand = vi.fn();
  const render = (key: string) =>
    root.render(
      <GameDetailFeature
        key={key}
        gameId="game"
        initialGame={game}
        backLabel="Back"
        onBack={() => {}}
        onOpenBrand={openBrand}
        onOpenSnapshots={() => {}}
      />,
    );
  try {
    await initializeGameData();
    await act(async () => render("remote"));
    const title = container.querySelector("h1")!;
    const brandRow = title.nextElementSibling!.firstElementChild!.firstElementChild!;
    const links = brandRow.nextElementSibling!;
    expect(title.textContent).toBe("Game Title");
    expect(brandRow.textContent).toContain("Remote Brand");
    expect(brandRow.textContent).not.toContain("10");
    expect(brandRow.textContent).not.toContain("brands.automatic");
    const brandButton = brandRow.querySelector<HTMLButtonElement>("button")!;
    await act(async () => {
      brandButton.click();
    });
    expect(openBrand).toHaveBeenLastCalledWith("erogamescape:10");
    expect(brandRow.querySelector('[aria-label="brands.openBrandPage"]')).toBeNull();
    const gameLink = links.querySelector<HTMLButtonElement>('[aria-label="erogamescape.openGamePage"]')!;
    const brandLink = links.querySelector<HTMLButtonElement>('[aria-label="brands.openBrandPage"]')!;
    expect(gameLink.textContent?.trim()).toBe("erogamescape.gamePage");
    expect(brandLink.textContent?.trim()).toBe("brands.gameBrand");
    await act(async () => {
      gameLink.click();
      brandLink.click();
    });
    expect(openBrand).toHaveBeenCalledTimes(1);
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.org/~ap2/ero/toukei_kaiseki/game.php?game=123");
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.org/~ap2/ero/toukei_kaiseki/brand.php?brand=10");

    brands.games[0].selection = { kind: "local", id: "local-1" };
    brands.games[0].effective = { kind: "local", id: "local-1" };
    await act(async () => refreshGameData());
    await act(async () => render("local"));
    expect(container.textContent).toContain("Local Brand");
    const localButton = Array.from(container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes("Local Brand"),
    )!;
    await act(async () => {
      localButton.click();
    });
    expect(openBrand).toHaveBeenLastCalledWith("local:local-1");
    expect(container.querySelector('[aria-label="brands.local"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="brands.openBrandPage"]')).toBeNull();
    expect(container.querySelector('[aria-label="erogamescape.openGamePage"]')).not.toBeNull();

    brands.games[0].selection = { kind: "auto" };
    brands.games[0].effective = null;
    await act(async () => refreshGameData());
    await act(async () => render("unassigned"));
    const unassignedRow = container.querySelector("h1")!.nextElementSibling!.firstElementChild!.firstElementChild!;
    expect(unassignedRow.textContent).toContain("brands.unassigned");
    expect(unassignedRow.querySelector("button")).toBeNull();
    // The first load and the two refreshes above: showing a game loads nothing by itself.
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "get_game_data_snapshot")).toHaveLength(3);
    expect(
      mocks.invoke.mock.calls.some(([command]) =>
        ["get_game", "get_brands", "get_erogamescape_link", "get_game_total_playtime"].includes(command),
      ),
    ).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps the loaded brand and game link when a refresh fails", async () => {
  mocks.invoke.mockResolvedValue(gameDataFixture(games, snapshot()));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game"
          initialGame={game}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    mocks.invoke.mockRejectedValue(new Error("refresh failed"));
    await act(async () => {
      await expect(refreshGameData()).rejects.toThrow("refresh failed");
    });
    expect(getGameDataState().error).toBeInstanceOf(Error);
    expect(container.textContent).toContain("Remote Brand");
    expect(container.querySelector('[aria-label="erogamescape.openGamePage"]')).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("links to VNDB alone when the game has no ErogameScape link", async () => {
  const linked = { ...games[0], linkedId: null, vndbId: "v1" };
  const brands: BrandSnapshot = {
    brands: [],
    games: [{ gameId: "game", selection: { kind: "auto" }, effective: null }],
  };
  mocks.invoke.mockResolvedValue(gameDataFixture([linked], brands));
  mocks.openUrl.mockResolvedValue(undefined);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game"
          initialGame={linked}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    expect(container.textContent).toContain("VNDB:");
    expect(container.textContent).not.toContain("ErogameScape:");
    expect(container.textContent).not.toContain("erogamescape.notLinked");
    await act(async () =>
      container.querySelector<HTMLButtonElement>('[aria-label="erogamescape.openGamePage"]')!.click(),
    );
    expect(mocks.openUrl).toHaveBeenCalledWith("https://vndb.org/v1");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("changes the brand through the game settings menu", async () => {
  const brands = snapshot();
  mocks.invoke.mockImplementation(async (command: string, args?: { selection: { kind: "local"; id: string } }) => {
    if (command === "get_game") return game;
    if (command === "get_game_data_snapshot") return gameDataFixture(games, brands);
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game Title" };
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return [];
    if (command === "get_background_mute_settings") return { delaySeconds: 0 };
    if (command === "set_game_brand" && args) {
      brands.games[0].selection = args.selection;
      brands.games[0].effective = args.selection;
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game"
          initialGame={game}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    const menu = container.querySelector<HTMLButtonElement>('[aria-label="games.changeSettings"]')!;
    await act(async () => {
      menu.click();
    });
    const change = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find(
      (item) => item.textContent === "brands.changeBrand",
    )!;
    expect(change).toBeDefined();
    await act(async () => {
      change.click();
    });
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    expect(dialog.textContent).toContain("brands.automaticOption");
    const local = Array.from(dialog.querySelectorAll("button")).find((button) =>
      button.textContent?.includes("Local Brand"),
    )!;
    await act(async () => {
      local.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_brand", {
      gameId: "game",
      selection: { kind: "local", id: "local-1" },
    });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(container.textContent).toContain("Local Brand");
    expect(container.textContent).not.toContain("brands.manualLocal");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("compares the total playtime with how long the game usually takes", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let typicalPlaytimeMinutes: number | null = null;
  let totalPlaytimeSeconds = 12.5 * 3600;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game") return game;
    if (command === "get_game_data_snapshot") {
      return gameDataFixture([{ ...games[0], totalPlaytimeSeconds, typicalPlaytimeMinutes }], snapshot());
    }
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game Title" };
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return [];
    if (command === "get_background_mute_settings") return { delaySeconds: 0 };
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const bar = () => container.querySelector<HTMLElement>('[style*="width"]');
  try {
    await initializeGameData();
    await act(async () =>
      root.render(
        <GameDetailFeature
          gameId="game"
          initialGame={game}
          backLabel="Back"
          onBack={() => {}}
          onOpenBrand={() => {}}
          onOpenSnapshots={() => {}}
        />,
      ),
    );
    expect(container.textContent).toContain("playtime.total");
    expect(container.textContent).not.toContain("playtime.typical");
    expect(bar()).toBeNull();

    typicalPlaytimeMinutes = 1500;
    await act(async () => refreshGameData());
    expect(container.textContent).toContain("playtime.typicalProgress");
    expect(bar()!.style.width).toBe("50%");

    totalPlaytimeSeconds = 30 * 3600;
    await act(async () => refreshGameData());
    expect(container.textContent).not.toContain("playtime.typicalProgress");
    expect(container.textContent).toContain("playtime.typicalHours");
    expect(bar()!.style.width).toBe("100%");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
