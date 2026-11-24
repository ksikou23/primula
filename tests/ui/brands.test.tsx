// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { BrandsFeature } from "../../src/features/brands/BrandsFeature";
import { GameBrand } from "../../src/features/brands/GameBrand";
import type { BrandSnapshot } from "../../src/features/brands/brands";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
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
  { gameId: "one", title: "Game One", executablePath: "one.exe", linkedId: 1 },
  { gameId: "two", title: "Game Two", executablePath: "two.exe", linkedId: null },
];

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
});

it("lists local and used remote brands, groups unassigned games and opens a game", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_brands") return initialSnapshot();
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  const select = vi.fn();
  const render = (selectedBrand: string | null) => root.render(<BrandsFeature
    onOpenGame={openGame} selectedBrand={selectedBrand} onSelectBrand={select} />);
  try {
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
    const game = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "Game Two")!;
    await act(async () => { game.click(); });
    expect(openGame).toHaveBeenCalledWith("two", { title: "Game Two", executablePath: "two.exe", linkedId: null });
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps a selected remote brand visible after its last game is reassigned", async () => {
  const snapshot = initialSnapshot();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_brands") return snapshot;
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
    snapshot.games[0].selection = { kind: "local", id: "local-1" };
    snapshot.games[0].effective = { kind: "local", id: "local-1" };
    await act(async () => render());
    expect(container.textContent).toContain("Remote Brand");
    expect(container.textContent).toContain("brands.noGames");
    expect(container.textContent).not.toContain("brands.notFound");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("allows a game without a work link to use a cached ErogameScape brand", async () => {
  const snapshot = initialSnapshot();
  mocks.invoke.mockImplementation(async (command: string, args?: { gameId: string; selection: { kind: "erogamescape"; id: string } }) => {
    if (command === "get_brands") return snapshot;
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
  try {
    await act(async () => root.render(<GameBrand gameId="two" revision={0} />));
    expect(container.textContent).toContain("brands.unassigned");
    const change = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "brands.change")!;
    await act(async () => { change.click(); });
    const choice = Array.from(document.querySelectorAll("button")).find((button) => button.textContent?.includes("Unused Brand"))!;
    await act(async () => { choice.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_brand", { gameId: "two", selection: { kind: "erogamescape", id: "20" } });
    expect(container.textContent).toContain("Unused Brand");
    expect(container.textContent).toContain("brands.manualErogamescape");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports duplicate local names and permits retrying creation", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_brands") return initialSnapshot();
    if (command === "list_games") return games;
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<BrandsFeature onOpenGame={() => {}} selectedBrand={null} onSelectBrand={() => {}} />));
    const add = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "brands.add")!;
    await act(async () => { add.click(); });
    const input = document.querySelector<HTMLInputElement>('[role="dialog"] input')!;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => { setter.call(input, "Local Brand"); input.dispatchEvent(new Event("input", { bubbles: true })); });
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "get_brands") return initialSnapshot();
      if (command === "list_games") return games;
      if (command === "save_local_brand") throw "duplicate_name";
      throw new Error(`Unexpected command: ${command}`);
    });
    const save = Array.from(document.querySelectorAll("button")).find((button) => button.textContent === "brands.save")!;
    await act(async () => { save.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("save_local_brand", { id: null, name: "Local Brand", furigana: "" });
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("brands.duplicateName");
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "get_brands") return initialSnapshot();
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
