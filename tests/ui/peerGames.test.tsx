// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { GamesFeature } from "../../src/features/games/GamesFeature";
import { PeerGameDetailFeature } from "../../src/features/games/PeerGameDetailFeature";
import type { PeerGame } from "../../src/features/games/peerGames";
import { TooltipProvider } from "../../src/components/ui/tooltip";
import { initializeGameData, disposeGameData } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  events: new Map<string, () => void>(),
  t: (key: string, values?: Record<string, string>) => (values ? `${key}:${Object.values(values).join("/")}` : key),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, listener: () => void) => {
    mocks.events.set(event, listener);
    return () => mocks.events.delete(event);
  },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: mocks.t, i18n: { language: "ja", getFixedT: () => mocks.t } }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    values: { gameSort: "title_ascending", gameSortReversed: false, prioritizeRunningGames: false },
    saving: {},
    playtime: { activeOnly: false, displayDays: false, displayFormat: "colon" },
  }),
  setUiSetting: vi.fn(),
}));
vi.mock("../../src/features/games/runningGames", () => ({
  useRetainedRunningGames: () => new Set(),
  useRunningGames: () => ({ status: "loading" }),
}));
vi.mock("../../src/features/games/useThumbnailCache", () => ({ setVisibleThumbnailTargets: () => {} }));
vi.mock("../../src/features/games/GameCover", () => ({
  GameCover: ({ gameId }: { gameId: string }) => <span>{`cover-${gameId}`}</span>,
}));

it("lists other PCs' games among this PC's and opens the details of one or its stream", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot")
      return gameDataFixture(
        ["A", "C"].map((title) => ({
          gameId: title.toLowerCase(),
          title,
          executablePath: `${title}.exe`,
          linkedId: null,
          furigana: null,
          releaseDate: null,
          lastPlayedAt: null,
          totalPlaytimeSeconds: 0,
        })),
      );
    if (command === "get_peer_games")
      return {
        games: [
          {
            gameId: "peer:pc1:game-b",
            pcId: "pc1",
            pcName: "pc-b",
            peerGameId: "game-b",
            title: "B",
            romanizedTitle: null,
            furigana: null,
            releaseDate: null,
            lastPlayedAt: null,
            totalPlaytimeSeconds: 0,
            running: true,
            streaming: true,
          },
        ],
        failedPcs: [],
      };
    if (command === "open_remote_game") return null;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
    IntersectionObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    const openPeerGame = vi.fn();
    await act(async () => root.render(<GamesFeature onOpenGame={() => {}} onOpenPeerGame={openPeerGame} />));
    const items = Array.from(container.querySelectorAll("ul > li"), (item) => item.textContent);
    expect(items).toEqual(["cover-aA", "●games.running●games.peer.streamingpc-bB", "cover-cC"]);
    expect(container.querySelector("#games-pc-filter")).not.toBeNull();

    // Coming back to Primula reads them again, though not right after the last time.
    const reads = () => mocks.invoke.mock.calls.filter(([command]) => command === "get_peer_games").length;
    const before = reads();
    await act(async () => window.dispatchEvent(new Event("focus")));
    expect(reads()).toBe(before);
    const now = Date.now();
    vi.spyOn(Date, "now").mockReturnValue(now + 16_000);
    await act(async () => window.dispatchEvent(new Event("focus")));
    expect(reads()).toBe(before + 1);
    vi.restoreAllMocks();
    // A change that the hub reports is read at once.
    await act(async () => mocks.events.get("peer-games-changed")?.());
    expect(reads()).toBe(before + 2);
    const details = container.querySelector<HTMLButtonElement>('[aria-label="games.peer.openDetails:B/pc-b"]')!;
    await act(async () => details.click());
    expect(openPeerGame).toHaveBeenCalledWith(expect.objectContaining({ gameId: "peer:pc1:game-b" }));
    expect(mocks.invoke).not.toHaveBeenCalledWith("open_remote_game", expect.anything());
    const play = container.querySelector<HTMLButtonElement>('[aria-label="games.peer.play:B/pc-b"]')!;
    await act(async () => play.click());
    expect(mocks.invoke).toHaveBeenCalledWith("open_remote_game", {
      gameId: "peer:pc1:game-b",
      name: "games.peer.deviceName",
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
    disposeGameData();
  }
});

it("offers no PC filter without other PCs", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_game_data_snapshot")
      return gameDataFixture([
        {
          gameId: "a",
          title: "A",
          executablePath: "A.exe",
          linkedId: null,
          furigana: null,
          releaseDate: null,
          lastPlayedAt: null,
          totalPlaytimeSeconds: 0,
        },
      ]);
    if (command === "get_peer_games") return { games: [], failedPcs: [] };
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await initializeGameData();
    await act(async () => root.render(<GamesFeature onOpenGame={() => {}} />));
    expect(container.querySelector("ul > li")?.textContent).toBe("cover-aA");
    expect(container.querySelector("#games-pc-filter")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    disposeGameData();
  }
});

it("shows the details of another PC's game and the day chosen, and says when that PC is too old", async () => {
  Object.assign(globalThis, {
    IS_REACT_ACT_ENVIRONMENT: true,
    ResizeObserver: class {
      observe() {}
      disconnect() {}
    },
    IntersectionObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  const game: PeerGame = {
    gameId: "peer:pc1:game-b",
    pcId: "pc1",
    pcName: "pc-b",
    peerGameId: "game-b",
    title: "B",
    romanizedTitle: null,
    furigana: null,
    searchTerms: null,
    releaseDate: null,
    lastPlayedAt: null,
    totalPlaytimeSeconds: 3600,
    running: false,
    streaming: false,
  };
  let outdated = false;
  mocks.invoke.mockImplementation(async (command: string, args?: { date: string | null }) => {
    if (command === "get_peer_games") return { games: [game], failedPcs: [] };
    if (command === "open_remote_game") return null;
    if (command !== "get_peer_game_details") throw new Error(`Unexpected command: ${command}`);
    if (outdated) throw "peer_invalid_response";
    return {
      linkedId: 123,
      vndbId: "v17",
      brand: { kind: "erogamescape", id: "10", name: "Brand", furigana: null },
      romanizedBrand: null,
      totalPlaytimeSeconds: 3600,
      typicalPlaytimeMinutes: 600,
      days: [
        { date: "2026-01-29", playtimeSeconds: 1200 },
        { date: "2026-01-30", playtimeSeconds: 2400 },
      ],
      date: args?.date ?? "2026-01-30",
      activity: { playtimeSeconds: args?.date ? 1200 : 2400, activityMinutes: [255, ...Array(179).fill(0)] },
    };
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const render = (key: string) =>
    act(async () =>
      root.render(
        <TooltipProvider>
          <PeerGameDetailFeature key={key} initialGame={game} backLabel="back" onBack={() => {}} />
        </TooltipProvider>,
      ),
    );
  try {
    await render("first");
    expect(mocks.invoke).toHaveBeenCalledWith("get_peer_game_details", {
      pcId: "pc1",
      gameId: "game-b",
      date: null,
    });
    expect(container.querySelector("h1")?.textContent).toBe("B");
    expect(container.textContent).toContain("pc-b");
    expect(container.textContent).toContain("Brand");
    expect(container.textContent).toContain("playtime.total:1:00");
    expect(container.textContent).toContain("history.dailyTotal:0:40");
    const previous = container.querySelector<HTMLButtonElement>('[aria-label="history.previousDay"]')!;
    await act(async () => previous.click());
    expect(mocks.invoke).toHaveBeenCalledWith("get_peer_game_details", {
      pcId: "pc1",
      gameId: "game-b",
      date: "2026-01-29",
    });
    expect(container.textContent).toContain("history.dailyTotal:0:20");

    outdated = true;
    await render("second");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("games.peer.detailsOutdated:pc-b");
    // What the list has is still shown, and the stream can be opened.
    expect(container.textContent).toContain("playtime.total:1:00");
    const play = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "games.peer.playLabel",
    )!;
    await act(async () => play.click());
    expect(mocks.invoke).toHaveBeenCalledWith("open_remote_game", expect.objectContaining({ gameId: game.gameId }));
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
