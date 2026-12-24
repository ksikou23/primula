// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { HomeFeature } from "../../src/features/home/HomeFeature";
import { disposeRunningGames, initializeRunningGames } from "../../src/features/games/runningGames";
import { disposeGameData, initializeGameData } from "../../src/gameData";
import { gameDataFixture } from "./gameDataFixture";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t, i18n: { language: "en" } }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ playtime: { displayDays: false, displayFormat: "colon" } }),
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => null }));
vi.mock("../../src/features/home/ProvisionalGames", () => ({ ProvisionalGames: () => null }));
vi.mock("../../src/features/games/PeerGameThumbnail", () => ({
  PeerGameThumbnail: () => null,
  PeerGameBadges: () => null,
}));

const game = (gameId: string, lastPlayedAt: string | null, registeredAt = "2025-12-01T00:00:00Z") => ({
  gameId,
  title: `Title ${gameId}`,
  executablePath: "C:\\Games\\Title\\game.exe",
  linkedId: null,
  furigana: null,
  vndbAliases: [],
  releaseDate: null,
  lastPlayedAt,
  registeredAt,
  totalPlaytimeSeconds: 60,
});
const played = [game("old", "2026-01-01T00:00:00Z"), game("new", "2026-01-03T00:00:00Z"), game("unplayed", null)];

const peerGame = (gameId: string, lastPlayedAt: string | null) => ({
  gameId,
  pcId: "pc-b",
  pcName: "PC B",
  peerGameId: gameId,
  title: `Title ${gameId}`,
  romanizedTitle: `Romanized ${gameId}`,
  furigana: null,
  releaseDate: null,
  lastPlayedAt,
  totalPlaytimeSeconds: 60,
  running: false,
  streaming: false,
});

async function renderHome(
  games: typeof played,
  running: string[],
  check: (container: HTMLElement, openGame: unknown, openPeerGame: unknown) => Promise<void> | void,
  peerGames: ReturnType<typeof peerGame>[] = [],
) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_peer_games") return { games: peerGames, failedPcs: [] };
    if (command === "get_game_data_snapshot") return gameDataFixture(games, { brands: [], games: [] });
    if (command === "get_running_games")
      return {
        status: "loaded",
        result: {
          games: games.filter(({ gameId }) => running.includes(gameId)),
          incomplete: false,
          uncertainGameIds: [],
        },
      };
    if (command === "get_playtime_status") return { games: [], notices: [], shutdownFailed: false };
    if (command === "get_running_games_audio") return running.map(() => ({ error: "audio_unavailable" }));
    if (command === "launch_game") return;
    if (command === "exit_running_game") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const openGame = vi.fn();
  const openPeerGame = vi.fn();
  try {
    await Promise.all([initializeGameData(), initializeRunningGames()]);
    await act(async () => root.render(<HomeFeature onOpenGame={openGame} onOpenPeerGame={openPeerGame} />));
    await check(container, openGame, openPeerGame);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    disposeGameData();
    disposeRunningGames();
    mocks.invoke.mockReset();
    vi.restoreAllMocks();
  }
}

const recentTitles = (container: HTMLElement) =>
  Array.from(container.querySelectorAll("li"), (item) => item.textContent);

it("lists the played games from the latest, to launch or open them", async () => {
  await renderHome(played, [], async (container, openGame) => {
    expect(container.textContent).not.toContain("home.runningGamesTitle");
    expect(recentTitles(container)).toEqual(["Title new", "Title old", "Title unplayed"]);
    const latest = container.querySelector("li")!;
    await act(async () => latest.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!.click());
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "new" });
    expect(openGame).not.toHaveBeenCalled();
    await act(async () => latest.querySelector<HTMLButtonElement>('[aria-label="games.openDetails"]')!.click());
    expect(openGame).toHaveBeenCalledWith("new", expect.objectContaining({ title: "Title new" }));
  });
});

it("lists a game not played yet at the time it was registered", async () => {
  const games = [...played, game("added", null, "2026-01-02T00:00:00Z")];
  await renderHome(games, [], (container) => {
    expect(recentTitles(container)).toEqual(["Title new", "Title added", "Title old", "Title unplayed"]);
  });
});

it("lists other PCs' played games among this PC's, in the title for the language, to open them", async () => {
  await renderHome(
    played,
    [],
    async (container, openGame, openPeerGame) => {
      expect(recentTitles(container)).toEqual(["PC BRomanized peer-new", "Title new", "Title old", "Title unplayed"]);
      const latest = container.querySelector("li")!;
      await act(async () => latest.querySelector<HTMLButtonElement>('[aria-label="games.peer.openDetails"]')!.click());
      expect(openPeerGame).toHaveBeenCalledWith(
        expect.objectContaining({ gameId: "peer-new", title: "Romanized peer-new" }),
      );
      expect(openGame).not.toHaveBeenCalled();
    },
    [peerGame("peer-new", "2026-01-04T00:00:00Z"), peerGame("peer-unplayed", null)],
  );
});

it("shows a running game only as running", async () => {
  await renderHome(played, ["new"], (container) => {
    expect(container.textContent).toContain("home.runningGamesTitle");
    expect(container.textContent!.split("Title new")).toHaveLength(2);
    expect(container.textContent).toContain("Title old");
  });
});

it("closes or force quits a running game after asking which", async () => {
  await renderHome(played, ["new"], async () => {
    const button = (text: string) =>
      Array.from(document.body.querySelectorAll("button")).find((item) => item.textContent === text)!;
    for (const [choice, force] of [
      ["home.closeGame", false],
      ["home.terminateGame", true],
    ] as const) {
      await act(async () => button("home.exitGameLabel").click());
      expect(document.body.textContent).toContain("home.exitGameTitle");
      await act(async () => button(choice).click());
      expect(mocks.invoke).toHaveBeenCalledWith("exit_running_game", { gameId: "new", force });
      mocks.invoke.mockClear();
    }
  });
});

it("tells how to add a game while none is registered", async () => {
  await renderHome([], [], (container) => {
    expect(container.textContent).toContain("home.noGames");
    expect(container.textContent).not.toContain("home.recentGamesTitle");
  });
});
