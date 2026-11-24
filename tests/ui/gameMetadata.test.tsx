// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GameDetailFeature } from "../../src/features/games/GameDetailFeature";
import type { BrandSnapshot } from "../../src/features/brands/brands";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openUrl: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ saving: {} }),
  isSettingSaving: () => false,
  trackSettingsSave: vi.fn(),
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div>cover</div> }));
vi.mock("../../src/features/games/runningGames", () => ({ watchRunningGames: () => () => {} }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({ update: { status: "idle", generation: 0 } }),
  trackErogamescapeOperation: (action: () => Promise<unknown>) => action(),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("../../src/features/playtime/usePlaytimeSaved", () => ({
  usePlaytimeSaved: () => ({ initialized: false, error: false, revision: 0 }),
}));

const game = { title: "Game Title", executablePath: "C:\\game.exe", linkedId: 123 };
const snapshot = (): BrandSnapshot => ({
  brands: [
    { kind: "erogamescape", id: "10", name: "Remote Brand", furigana: null },
    { kind: "local", id: "local-1", name: "Local Brand", furigana: null },
  ],
  games: [{ gameId: "game", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "10" } }],
});

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => {
  vi.unstubAllGlobals();
  mocks.invoke.mockReset();
  mocks.openUrl.mockReset();
  vi.restoreAllMocks();
});

it("shows brand, executable path, and game and brand links in order", async () => {
  const brands = snapshot();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game") return game;
    if (command === "get_brands") return brands;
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
  const render = (key: string) => root.render(<GameDetailFeature key={key} gameId="game" initialGame={game}
    backLabel="Back" onBack={() => {}} onOpenBrand={openBrand} />);
  try {
    await act(async () => render("remote"));
    const title = container.querySelector("h1")!;
    const brandRow = title.nextElementSibling!;
    const path = brandRow.nextElementSibling!;
    const links = path.nextElementSibling!;
    expect(title.textContent).toBe("Game Title");
    expect(brandRow.textContent).toContain("Remote Brand");
    expect(brandRow.textContent).not.toContain("10");
    expect(brandRow.textContent).not.toContain("brands.automatic");
    const brandButton = brandRow.querySelector<HTMLButtonElement>("button")!;
    await act(async () => { brandButton.click(); });
    expect(openBrand).toHaveBeenLastCalledWith("erogamescape:10");
    expect(brandRow.querySelector('[aria-label="brands.openBrandPage"]')).toBeNull();
    expect(path.textContent).toBe("C:\\game.exe");
    const gameLink = links.querySelector<HTMLButtonElement>('[aria-label="erogamescape.openGamePage"]')!;
    const brandLink = links.querySelector<HTMLButtonElement>('[aria-label="brands.openBrandPage"]')!;
    expect(gameLink.textContent?.trim()).toBe("erogamescape.gamePage");
    expect(brandLink.textContent?.trim()).toBe("brands.gameBrand");
    await act(async () => { gameLink.click(); brandLink.click(); });
    expect(openBrand).toHaveBeenCalledTimes(1);
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/game.php?game=123");
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/brand.php?brand=10");

    brands.games[0].selection = { kind: "local", id: "local-1" };
    brands.games[0].effective = { kind: "local", id: "local-1" };
    await act(async () => render("local"));
    expect(container.textContent).toContain("Local Brand");
    const localButton = Array.from(container.querySelectorAll("button")).find((button) => button.textContent?.includes("Local Brand"))!;
    await act(async () => { localButton.click(); });
    expect(openBrand).toHaveBeenLastCalledWith("local:local-1");
    expect(container.querySelector('[aria-label="brands.local"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="brands.openBrandPage"]')).toBeNull();
    expect(container.querySelector('[aria-label="erogamescape.openGamePage"]')).not.toBeNull();

    brands.games[0].selection = { kind: "auto" };
    brands.games[0].effective = null;
    await act(async () => render("unassigned"));
    const unassignedRow = container.querySelector("h1")!.nextElementSibling!;
    expect(unassignedRow.textContent).toContain("brands.unassigned");
    expect(unassignedRow.querySelector("button")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows an initial brand while loading fresh data but waits for the dialog choices", async () => {
  let resolveBrands!: (snapshot: BrandSnapshot) => void;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "get_game") return Promise.resolve(game);
    if (command === "get_brands") return new Promise<BrandSnapshot>((resolve) => { resolveBrands = resolve; });
    if (command === "get_erogamescape_link") return Promise.resolve({ linkedId: 123, linkedTitle: "Game Title" });
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return Promise.resolve([]);
    if (command === "get_background_mute_settings") return Promise.resolve({ delaySeconds: 0 });
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openBrand = vi.fn();
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game"
      initialGame={{ ...game, initialBrand: { status: "assigned", brand: snapshot().brands[0] } }}
      backLabel="Back" onBack={() => {}} onOpenBrand={openBrand} />));
    const brandRow = container.querySelector("h1")!.nextElementSibling!;
    expect(brandRow.textContent).toContain("Remote Brand");
    await act(async () => { brandRow.querySelector<HTMLButtonElement>("button")!.click(); });
    expect(openBrand).toHaveBeenCalledWith("erogamescape:10");
    expect(container.querySelector('[aria-label="brands.openBrandPage"]')).not.toBeNull();
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="games.changeSettings"]')!.click(); });
    const change = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'))
      .find((item) => item.textContent === "brands.changeBrand")!;
    await act(async () => { change.click(); });
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    expect(dialog.textContent).toContain("brands.loading");
    expect(dialog.textContent).not.toContain("Remote Brand");
    const fresh = snapshot();
    fresh.games[0].selection = { kind: "local", id: "local-1" };
    fresh.games[0].effective = { kind: "local", id: "local-1" };
    await act(async () => resolveBrands(fresh));
    expect(brandRow.textContent).toContain("Local Brand");
    expect(container.querySelector('[aria-label="brands.openBrandPage"]')).toBeNull();
    expect(dialog.textContent).toContain("Local Brand");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("replaces initial unassigned data with a visible error if brand loading fails", async () => {
  let rejectBrands!: (error: Error) => void;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "get_game") return Promise.resolve(game);
    if (command === "get_brands") return new Promise<BrandSnapshot>((_, reject) => { rejectBrands = reject; });
    if (command === "get_erogamescape_link") return Promise.resolve({ linkedId: 123, linkedTitle: "Game Title" });
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return Promise.resolve([]);
    if (command === "get_background_mute_settings") return Promise.resolve({ delaySeconds: 0 });
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game"
      initialGame={{ ...game, initialBrand: { status: "unassigned" } }}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    expect(container.textContent).toContain("brands.unassigned");
    await act(async () => rejectBrands(new Error("load failed")));
    expect(container.textContent).toContain("brands.loadError");
    expect(container.textContent).not.toContain("brands.unassigned");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps the path and game link available when brand loading fails", async () => {
  let brandLoadFailed = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game") return game;
    if (command === "get_brands") {
      if (brandLoadFailed) throw new Error("brand load failed");
      return snapshot();
    }
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game Title" };
    if (command === "list_playtime_games" || command === "list_game_background_mute_overrides") return [];
    if (command === "get_background_mute_settings") return { delaySeconds: 0 };
    throw new Error(`Unexpected command: ${command}`);
  });

  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameDetailFeature gameId="game" initialGame={game}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    expect(container.textContent).toContain("brands.loadError");
    expect(container.textContent).toContain("C:\\game.exe");
    expect(container.querySelector('[aria-label="erogamescape.openGamePage"]')).not.toBeNull();
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="games.changeSettings"]')!.click(); });
    const change = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'))
      .find((item) => item.textContent === "brands.changeBrand")!;
    await act(async () => { change.click(); });
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    expect(dialog.textContent).toContain("brands.loadError");
    brandLoadFailed = false;
    const retry = Array.from(dialog.querySelectorAll("button")).find((button) => button.textContent === "audio.retry")!;
    await act(async () => { retry.click(); });
    expect(dialog.textContent).toContain("Remote Brand");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("changes the brand through the game settings menu", async () => {
  const brands = snapshot();
  mocks.invoke.mockImplementation(async (command: string, args?: { selection: { kind: "local"; id: string } }) => {
    if (command === "get_game") return game;
    if (command === "get_brands") return brands;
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
    await act(async () => root.render(<GameDetailFeature gameId="game" initialGame={game}
      backLabel="Back" onBack={() => {}} onOpenBrand={() => {}} />));
    const menu = container.querySelector<HTMLButtonElement>('[aria-label="games.changeSettings"]')!;
    await act(async () => { menu.click(); });
    const change = Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'))
      .find((item) => item.textContent === "brands.changeBrand")!;
    expect(change).toBeDefined();
    await act(async () => { change.click(); });
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    expect(dialog.textContent).toContain("brands.automaticOption");
    const local = Array.from(dialog.querySelectorAll("button")).find((button) => button.textContent?.includes("Local Brand"))!;
    await act(async () => { local.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_brand", { gameId: "game", selection: { kind: "local", id: "local-1" } });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(container.textContent).toContain("Local Brand");
    expect(container.textContent).not.toContain("brands.manualLocal");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
