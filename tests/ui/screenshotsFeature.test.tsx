// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ScreenshotsFeature } from "../../src/features/screenshots/ScreenshotsFeature";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => undefined }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: Record<string, unknown>) =>
      values?.count === undefined ? key : `${key}:${String(values.count)}`,
    i18n: { language: "en", resolvedLanguage: "en" },
  }),
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({
  GameThumbnail: ({ gameId }: { gameId: string }) => <span data-cover={gameId} />,
}));
vi.mock("@/gameData", () => ({
  useGameData: () => ({
    data: {
      gamesById: new Map(
        ["game-a", "game-b"].map((gameId, index) => [
          gameId,
          {
            gameId,
            title: `Title ${index + 1}`,
            executablePath: `C:\\Games\\Title${index + 1}\\game.exe`,
            linkedId: null,
          },
        ]),
      ),
    },
  }),
}));

const shot = (folder: string, second: number) => ({
  path: `C:\\Pictures\\Primula\\${folder}\\20260101-12000${second}.png`,
  modifiedAt: Date.UTC(2026, 0, 1, 12, 0, second),
});
const games = [
  { gameId: "game-b", count: 2, latest: shot("Title 2", 5) },
  { gameId: "game-a", count: 1, latest: shot("Title 1", 3) },
  // A game no longer in the list is left out.
  { gameId: "game-gone", count: 1, latest: shot("Gone", 1) },
];

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
      observe() {
        this.callback([{ isIntersecting: true }]);
      }
      disconnect() {}
    },
  );
  let next = 0;
  URL.createObjectURL = vi.fn(() => `blob:${(next += 1)}`);
  URL.revokeObjectURL = vi.fn();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_screenshot_games") return games;
    if (command === "list_screenshots")
      return { folder: "C:\\Pictures\\Primula\\Title 2", screenshots: [shot("Title 2", 5), shot("Title 2", 4)] };
    if (command === "get_screenshot_thumbnail") return new ArrayBuffer(4);
    return undefined;
  });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  mocks.invoke.mockReset();
  vi.unstubAllGlobals();
});

it("lists the games with screenshots, the most recently taken first", async () => {
  const onSelect = vi.fn();
  await act(async () =>
    root.render(<ScreenshotsFeature screenshotGame={null} onSelectScreenshotGame={onSelect} onOpenGame={() => {}} />),
  );
  const cards = Array.from(container.querySelectorAll("li button"));
  expect(cards.map((card) => card.textContent?.split("screenshots.count")[0])).toEqual(["Title 2", "Title 1"]);
  expect(cards[0].textContent).toContain("screenshots.count:2");
  expect(cards[0].querySelector("img")).not.toBeNull();
  expect(cards.map((card) => card.querySelector("[data-cover]")?.getAttribute("data-cover"))).toEqual([
    "game-b",
    "game-a",
  ]);
  expect(mocks.invoke).toHaveBeenCalledWith("get_screenshot_thumbnail", {
    gameId: "game-b",
    path: games[0].latest.path,
  });

  await act(async () => (cards[0] as HTMLButtonElement).click());
  expect(onSelect).toHaveBeenCalledWith("game-b");
});

it("shows every screenshot of the chosen game and opens its details", async () => {
  const onOpenGame = vi.fn();
  const onSelect = vi.fn();
  await act(async () =>
    root.render(
      <ScreenshotsFeature screenshotGame="game-b" onSelectScreenshotGame={onSelect} onOpenGame={onOpenGame} />,
    ),
  );
  expect(container.textContent).toContain("Title 2");
  expect(mocks.invoke).toHaveBeenCalledWith("list_screenshots", { gameId: "game-b" });
  expect(container.querySelectorAll("li")).toHaveLength(2);

  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find((element) => element.textContent === text)!;
  await act(async () => button("screenshots.openDetails").click());
  expect(onOpenGame).toHaveBeenCalledWith("game-b", {
    title: "Title 2",
    executablePath: "C:\\Games\\Title2\\game.exe",
    linkedId: null,
  });
  await act(async () => button("screenshots.backToList").click());
  expect(onSelect).toHaveBeenCalledWith(null);
});

it("says when no game has screenshots", async () => {
  mocks.invoke.mockImplementation(async () => []);
  await act(async () =>
    root.render(<ScreenshotsFeature screenshotGame={null} onSelectScreenshotGame={() => {}} onOpenGame={() => {}} />),
  );
  expect(container.textContent).toContain("screenshots.noGames");
});
