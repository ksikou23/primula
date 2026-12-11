// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ProvisionalGames } from "../../src/features/home/ProvisionalGames";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string) => key,
  load: undefined as (() => Promise<boolean>) | undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("@/lib/backendChanges", () => ({
  watchBackendChanges: (_events: string[], load: () => Promise<boolean>) => {
    mocks.load = load;
    void load();
    return () => {};
  },
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    values: { erogamescapeOnRegistration: false },
    playtime: { displayDays: false, displayFormat: "colon" },
    saving: {},
  }),
}));
vi.mock("@/features/settings/general/erogamescapeUpdate", () => ({
  trackErogamescapeOperation: (operation: () => Promise<unknown>) => operation(),
}));

const game = {
  gameId: "game-id",
  title: "Game",
  executablePath: "C:\\Games\\Title\\game.exe",
  engine: "Engine",
  titleMatch: "window",
  totalSeconds: 3600,
};
let games: (typeof game)[];
let container: HTMLDivElement;
let root: Root;

function button(label: string) {
  const found = [...document.body.querySelectorAll("button")].filter((element) => element.textContent === label);
  // The dialog's button comes after the one in the list.
  return found[found.length - 1];
}

async function click(label: string) {
  await act(async () => button(label).click());
}

beforeEach(async () => {
  games = [game];
  mocks.invoke.mockReset();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

function respond(commands: Record<string, (args: Record<string, unknown>) => unknown>) {
  mocks.invoke.mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === "list_provisional_games") return games;
    if (commands[command]) return commands[command](args);
    throw new Error(`Unexpected command: ${command}`);
  });
}

it("registers a game under the title entered, after accepting that Sandboxie is unknown", async () => {
  respond({
    confirm_provisional_game: ({ allowUnverified }) => {
      if (!allowUnverified) throw "sandboxie_detection_error";
      return "game-id";
    },
  });
  await act(async () => root.render(<ProvisionalGames />));
  expect(document.body.textContent).toContain(game.executablePath);
  expect(document.body.textContent).toContain("home.provisional.titleMatch.window");

  await click("home.provisional.register");
  const input = document.body.querySelector("input")!;
  expect(input.value).toBe("Game");
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  await act(async () => {
    setValue.call(input, "Renamed");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await click("home.provisional.register");
  expect(mocks.invoke).toHaveBeenLastCalledWith("confirm_provisional_game", {
    gameId: "game-id",
    title: "Renamed",
    allowUnverified: false,
  });
  expect(document.body.textContent).toContain("home.sandboxieDetectionDescription");

  await click("home.sandboxieRegisterNormal");
  expect(mocks.invoke).toHaveBeenLastCalledWith("confirm_provisional_game", {
    gameId: "game-id",
    title: "Renamed",
    allowUnverified: true,
  });
  expect(document.body.querySelector("form")).toBeNull();
});

it("removes a game only once confirmed and shows nothing without games", async () => {
  respond({ dismiss_provisional_game: () => undefined });
  await act(async () => root.render(<ProvisionalGames />));
  await click("home.provisional.dismiss");
  expect(mocks.invoke).not.toHaveBeenCalledWith("dismiss_provisional_game", expect.anything());
  await click("home.provisional.dismiss");
  expect(mocks.invoke).toHaveBeenCalledWith("dismiss_provisional_game", { gameId: "game-id" });

  games = [];
  await act(async () => void (await mocks.load!()));
  expect(container.textContent).toBe("");
});

it("shows why a game could not be registered and keeps the title", async () => {
  respond({
    confirm_provisional_game: () => {
      throw "not_found";
    },
  });
  await act(async () => root.render(<ProvisionalGames />));
  await click("home.provisional.register");
  await click("home.provisional.register");
  expect(document.body.textContent).toContain("home.provisional.errors.not_found");
  expect(document.body.querySelector("input")!.value).toBe("Game");
});
