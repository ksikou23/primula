// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { BrandsFeature } from "../../src/features/brands/BrandsFeature";
import { GameMetadata } from "../../src/features/games/GameMetadata";
import type { BrandSnapshot } from "../../src/features/brands/brands";
import { initializeGameData, disposeGameData } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  openUrl: vi.fn(),
  setUiSetting: vi.fn(),
  values: { gameSort: "recently_registered", gameSortReversed: false, prioritizeRunningGames: false },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("react-i18next", () => ({
  useTranslation: () => {
    const t = (key: string) => key;
    return { t, i18n: { language: "en", getFixedT: () => t } };
  },
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ values: mocks.values, saving: {} }),
  setUiSetting: mocks.setUiSetting,
}));
vi.mock("../../src/features/games/runningGames", () => ({
  useRetainedRunningGames: () => new Set(["two"]),
  useRunningGames: () => ({ status: "loaded", gameIds: new Set(["two"]) }),
  watchRunningGames: (callback: (status: { status: "loaded"; gameIds: Set<string> }) => void) => {
    callback({ status: "loaded", gameIds: new Set(["two"]) });
    return () => {};
  },
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({ setVisibleThumbnailTargets: () => {} }));
vi.mock("../../src/features/games/GameThumbnail", () => ({
  GameThumbnail: ({ gameId }: { gameId: string }) => <span data-testid={`thumbnail-${gameId}`} />,
}));
vi.mock("../../src/features/games/ErogamescapeLink", () => ({ ErogamescapeLink: () => <span>game link</span> }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({ update: { status: "idle", generation: 0 } }),
}));

const initialSnapshot = (): BrandSnapshot => ({
  brands: [
    { kind: "local", id: "local-1", name: "Local Brand", furigana: null },
    { kind: "erogamescape", id: "10", name: "Remote Brand", furigana: null },
    { kind: "erogamescape", id: "20", name: "Unused Brand", furigana: null },
  ],
  games: [
    { gameId: "one", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "10" } },
    { gameId: "two", selection: { kind: "auto" }, effective: null },
  ],
});
const games = [
  { gameId: "one", title: "Game One", executablePath: "one.exe", linkedId: 1, furigana: null, releaseDate: null, lastPlayedAt: null, totalPlaytimeSeconds: 0 },
  { gameId: "two", title: "Game Two", executablePath: "two.exe", linkedId: null, furigana: null, releaseDate: null, lastPlayedAt: null, totalPlaytimeSeconds: 0 },
];

afterEach(() => {
  disposeGameData();
  mocks.invoke.mockReset();
  mocks.openUrl.mockReset();
  mocks.setUiSetting.mockReset();
  mocks.values.gameSort = "recently_registered";
  mocks.values.gameSortReversed = false;
  mocks.values.prioritizeRunningGames = false;
  vi.restoreAllMocks();
});

it("opens a brand page from the list without selecting the brand and reports failure", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games, initialSnapshot());
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  mocks.openUrl.mockRejectedValueOnce(new Error("open failed")).mockResolvedValue(undefined);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const select = vi.fn();
  try {
    await initializeGameData();
    await act(async () => root.render(<BrandsFeature
      onOpenGame={() => {}} selectedBrand={null} onSelectBrand={select} />));
    const link = container.querySelector<HTMLButtonElement>('[aria-label="brands.openBrandPage"]')!;
    expect(container.querySelectorAll('[aria-label="brands.openBrandPage"]')).toHaveLength(1);
    const brandButton = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "Remote Brand")!;
    expect(brandButton.nextElementSibling?.contains(link)).toBe(true);
    await act(async () => { link.click(); });
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/brand.php?brand=10");
    expect(select).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("erogamescape.openGamePageError");
    await act(async () => { link.click(); });
    expect(container.querySelector('[role="alert"]')).toBeNull();
    await act(async () => { brandButton.click(); });
    expect(select).toHaveBeenCalledWith("erogamescape:10");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("lists local and used remote brands, groups unassigned games and opens a game", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games, initialSnapshot());
    if (command === "list_games") return games;
    if (command === "launch_game") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class { observe() {} disconnect() {} },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  const select = vi.fn();
  const render = (selectedBrand: string | null) => root.render(<BrandsFeature
    onOpenGame={openGame} selectedBrand={selectedBrand} onSelectBrand={select} />);
  try {
    await initializeGameData();
    await act(async () => render(null));
    expect(container.textContent).toContain("Local Brand");
    expect(container.querySelector('[aria-label="brands.local"]')).not.toBeNull();
    expect(container.textContent).toContain("Remote Brand");
    expect(container.textContent).not.toContain("Unused Brand");
    const unassigned = Array.from(container.querySelectorAll("button")).find((button) => button.textContent?.includes("brands.unassigned"))!;
    await act(async () => { unassigned.click(); });
    expect(select).toHaveBeenCalledWith("unassigned");
    await act(async () => render("unassigned"));
    expect(container.textContent).toContain("Game Two");
    expect(container.textContent).not.toContain("Game One");
    expect(container.querySelector('[data-testid="thumbnail-two"]')).not.toBeNull();
    expect(container.textContent).toContain("games.running");
    expect(container.querySelector('[role="switch"]')).not.toBeNull();
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "two" });
    expect(openGame).not.toHaveBeenCalled();
    const game = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "Game Two")!;
    await act(async () => { game.click(); });
    expect(openGame).toHaveBeenCalledWith("two", {
      title: "Game Two", executablePath: "two.exe", linkedId: null, initialRunning: true, initialBrand: { status: "unassigned" },
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps a selected remote brand visible after its last game is reassigned", async () => {
  const snapshot = initialSnapshot();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games, snapshot);
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = () => root.render(<BrandsFeature
    onOpenGame={() => {}} selectedBrand="erogamescape:10" onSelectBrand={() => {}} />);
  try {
    mocks.openUrl.mockResolvedValue(undefined);
    snapshot.games[0].selection = { kind: "local", id: "local-1" };
    snapshot.games[0].effective = { kind: "local", id: "local-1" };
    await initializeGameData();
    await act(async () => render());
    expect(container.textContent).toContain("Remote Brand");
    expect(container.textContent).toContain("brands.noGames");
    expect(container.textContent).not.toContain("brands.notFound");
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="brands.openBrandPage"]')!.click(); });
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/brand.php?brand=10");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("uses shared sorting and running priority within the selected brand", async () => {
  const snapshot = initialSnapshot();
  snapshot.games.push({ gameId: "three", selection: { kind: "auto" }, effective: null });
  const extraGame = { ...games[1], gameId: "three", title: "Alpha", executablePath: "three.exe" };
  mocks.values.gameSort = "title_ascending";
  mocks.values.prioritizeRunningGames = true;
  mocks.setUiSetting.mockResolvedValue(true);
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture([...games, extraGame], snapshot);
    if (command === "list_games") return [...games, extraGame];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class { observe() {} disconnect() {} },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<BrandsFeature
      onOpenGame={() => {}} selectedBrand="unassigned" onSelectBrand={() => {}} />));
    const titles = Array.from(container.querySelectorAll("li"), (item) =>
      item.querySelector(":scope > button")?.textContent);
    expect(titles).toEqual(["Game Two", "Alpha"]);
    expect(container.textContent).not.toContain("Game One");
    const direction = container.querySelector<HTMLButtonElement>('[aria-label="games.sort.switchToDescending"]')!;
    await act(async () => { direction.click(); });
    expect(mocks.setUiSetting).toHaveBeenCalledWith("gameSortReversed", true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("allows a game without a work link to use a cached ErogameScape brand", async () => {
  const snapshot = initialSnapshot();
  mocks.invoke.mockImplementation(async (command: string, args?: { gameId: string; selection: { kind: "erogamescape"; id: string } }) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games, snapshot);
    if (command === "set_game_brand" && args) {
      snapshot.games[1].selection = args.selection;
      snapshot.games[1].effective = args.selection;
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  function TestMetadata() {
    const [open, setOpen] = useState(false);
    return <>
      <button type="button" onClick={() => setOpen(true)}>open</button>
      <GameMetadata gameId="two" executablePath="two.exe"
        brandDialogOpen={open} onBrandDialogOpenChange={setOpen} onOpenBrand={() => {}} />
    </>;
  }
  try {
    await initializeGameData();
    await act(async () => root.render(<TestMetadata />));
    expect(container.textContent).toContain("brands.unassigned");
    const change = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "open")!;
    await act(async () => { change.click(); });
    const link = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="dialog"] [aria-label="brands.openBrandPage"]'))
      .find((button) => button.textContent?.includes("20"))!;
    mocks.openUrl.mockResolvedValue(undefined);
    await act(async () => { link.click(); });
    expect(mocks.openUrl).toHaveBeenCalledWith("https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/brand.php?brand=20");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_game_brand", expect.anything());
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
    const choice = Array.from(document.querySelectorAll("button")).find((button) => button.textContent?.includes("Unused Brand"))!;
    await act(async () => { choice.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_brand", { gameId: "two", selection: { kind: "erogamescape", id: "20" } });
    expect(container.textContent).toContain("Unused Brand");
    expect(container.textContent).not.toContain("brands.manualErogamescape");
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="brands.openBrandPage"]')!.click(); });
    expect(mocks.openUrl).toHaveBeenCalledTimes(2);
    await act(async () => { change.click(); });
    const selected = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button'))
      .find((button) => button.textContent?.includes("Unused Brand"))!;
    expect(selected.querySelector('[aria-label="brands.selected"]')).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports duplicate local names and permits retrying creation", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot") return gameDataFixture(games, initialSnapshot());
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<BrandsFeature onOpenGame={() => {}} selectedBrand={null} onSelectBrand={() => {}} />));
    const add = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "brands.add")!;
    await act(async () => { add.click(); });
    const input = document.querySelector<HTMLInputElement>('[role="dialog"] input')!;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => { setter.call(input, "Local Brand"); input.dispatchEvent(new Event("input", { bubbles: true })); });
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "get_game_data_snapshot") return gameDataFixture(games, initialSnapshot());
      if (command === "list_games") return games;
      if (command === "save_local_brand") throw "duplicate_name";
      throw new Error(`Unexpected command: ${command}`);
    });
    const save = Array.from(document.querySelectorAll("button")).find((button) => button.textContent === "brands.save")!;
    await act(async () => { save.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("save_local_brand", { id: null, name: "Local Brand", furigana: "" });
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("brands.duplicateName");
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "get_game_data_snapshot") return gameDataFixture(games, initialSnapshot());
      if (command === "list_games") return games;
      if (command === "save_local_brand") return;
      throw new Error(`Unexpected command: ${command}`);
    });
    await act(async () => { setter.call(input, "Another Brand"); input.dispatchEvent(new Event("input", { bubbles: true })); });
    await act(async () => { save.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("save_local_brand", { id: null, name: "Another Brand", furigana: "" });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
