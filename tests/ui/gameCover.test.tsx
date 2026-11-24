// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { GameCover } from "../../src/features/games/GameCover";
import { GameDetailFeature } from "../../src/features/games/GameDetailFeature";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../src/features/games/GameThumbnail", () => ({ GameThumbnail: () => <div data-testid="thumbnail">cover</div> }));
vi.mock("../../src/features/games/ErogamescapeLink", () => ({ ErogamescapeLink: () => null }));
vi.mock("../../src/features/games/GameSettings", () => ({ GameSettings: () => null }));
vi.mock("../../src/features/brands/GameBrand", () => ({ GameBrand: () => null }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: false, revision: 0 }),
}));
vi.mock("../../src/features/playtime/PlaytimeHistory", () => ({ PlaytimeHistory: () => null }));
vi.mock("../../src/features/playtime/usePlaytimeSaved", () => ({
  usePlaytimeSaved: () => ({ initialized: false, error: false, revision: 0 }),
}));

it("launches without opening details, prevents repeated clicks, and shows failure", async () => {
  let reject!: (reason: string) => void;
  mocks.invoke.mockReturnValue(new Promise((_, fail) => { reject = fail; }));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onOpen = vi.fn();
  try {
    await act(async () => root.render(<GameCover gameId="game-1" title="Game" revision="0" onOpen={onOpen} />));
    const launch = container.querySelector<HTMLButtonElement>('[aria-label="games.launchOrShow"]')!;
    expect(launch.title).toBe("games.launchOrShowLabel");
    await act(async () => { launch.click(); launch.click(); });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "game-1" });
    expect(onOpen).not.toHaveBeenCalled();
    expect(launch.disabled).toBe(true);
    await act(async () => { reject("focus_error"); });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("games.focusError");
    expect(launch.disabled).toBe(false);
    await act(async () => { container.querySelector<HTMLButtonElement>('[aria-label="games.openDetails"]')!.click(); });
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
    await act(async () => root.render(<GameDetailFeature gameId="game-1"
      initialGame={{ title: "Game", executablePath: "C:\\game.exe", linkedId: null }}
      backLabel="Back" onBack={() => {}} />));
    const launch = Array.from(container.querySelectorAll("button"))
      .find((button) => button.textContent?.includes("games.launchOrShowLabel"));
    expect(launch).toBeDefined();
    expect(container.querySelector('[data-testid="thumbnail"]')!.contains(launch!)).toBe(false);
    await act(async () => { launch!.click(); });
    expect(mocks.invoke).toHaveBeenCalledWith("launch_game", { gameId: "game-1" });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("games.focusError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
});
