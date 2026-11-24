// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import App from "../../src/App";
import type { GameDetails } from "../../src/features/games/GameDetailFeature";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: mocks.t, i18n: { language: "en" } }),
}));
vi.mock("@/components/ui/sidebar", () => ({
  SidebarProvider: ({ children }: { children: ReactNode }) => <>{children}</>,
  SidebarInset: ({ children }: { children: ReactNode }) => <>{children}</>,
}));
vi.mock("../../src/components/Sidebar", () => ({ Sidebar: () => null }));
vi.mock("../../src/features/playtime/PlaytimeNotifications", () => ({ PlaytimeNotifications: () => null }));
vi.mock("../../src/features/audio/AudioNotifications", () => ({ AudioNotifications: () => null }));
vi.mock("../../src/features/settings/SettingsNotifications", () => ({ SettingsNotifications: () => null }));
vi.mock("../../src/features/settings/general/ErogamescapeUpdateDialog", () => ({ ErogamescapeUpdateDialog: () => null }));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({ ready: true, starting: false, update: { status: "idle", generation: 0 } }),
  refreshErogamescapeUpdateStatus: vi.fn(),
  dismissOperationError: vi.fn(),
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({
  useThumbnailCache: () => {},
  setVisibleThumbnailTargets: () => {},
}));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/games/runningGames", () => ({ watchRunningGames: () => () => {} }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div>cover</div> }));
vi.mock("../../src/features/games/GameSettings", () => ({ GameSettings: () => null }));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("../../src/features/playtime/usePlaytimeSaved", () => ({
  usePlaytimeSaved: () => ({ initialized: false, error: false, revision: 0 }),
}));
vi.mock("../../src/features/games/GamesFeature", () => ({
  GamesFeature: ({ gameIds, onOpenGame }: {
    gameIds: Set<string>;
    onOpenGame: (gameId: string, initialGame: GameDetails) => void;
  }) => <div>
    {[...gameIds].map((id) => <button key={id} onClick={() => onOpenGame(id, {
      title: "Game", executablePath: "game.exe", linkedId: 123,
    })}>{id}</button>)}
  </div>,
}));
vi.mock("../../src/features/featureRegistry", async () => {
  const { BrandsFeature } = await import("../../src/features/brands/BrandsFeature");
  return { featureRegistry: [
    { id: "home", labelKey: "navigation.home", component: ({ onOpenGame }: {
      onOpenGame: (gameId: string, initialGame: GameDetails) => void;
    }) => <button onClick={() => onOpenGame("game", {
      title: "Game", executablePath: "game.exe", linkedId: 123,
    })}>open game</button> },
    { id: "brands", labelKey: "navigation.brands", component: BrandsFeature },
  ] };
});

it("opens the selected brand's game list from a game detail", async () => {
  const game = { title: "Game", executablePath: "game.exe", linkedId: 123 };
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "set_tray_menu_text") return;
    if (command === "get_game") return game;
    if (command === "get_erogamescape_link") return { linkedId: 123, linkedTitle: "Game" };
    if (command === "get_brands") return {
      brands: [{ kind: "erogamescape", id: "10", name: "Brand", furigana: null }],
      games: [{ gameId: "game", selection: { kind: "auto" }, effective: { kind: "erogamescape", id: "10" } }],
    };
    if (command === "list_games") return [{ gameId: "game", ...game }];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) => Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
  try {
    await act(async () => root.render(<App />));
    await act(async () => { button("open game").click(); });
    await act(async () => { button("Brand").click(); });
    expect(container.querySelector("h2")?.textContent).toBe("Brand");
    expect(button("game")).toBeDefined();
    await act(async () => { button("game").click(); });
    await act(async () => { button("history.backTo").click(); });
    expect(container.querySelector("h2")?.textContent).toBe("Brand");
    expect(button("game")).toBeDefined();
    await act(async () => { button("brands.back").click(); });
    expect(button("Brand")).toBeDefined();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.invoke.mockReset();
    vi.unstubAllGlobals();
  }
});
