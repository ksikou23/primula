// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FirstVersionDialog } from "../../src/features/games/FirstVersionDialog";
import { ProvisionalGames } from "../../src/features/home/ProvisionalGames";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string) => key,
  linkOnRegistration: false,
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
    values: { erogamescapeOnRegistration: mocks.linkOnRegistration },
    playtime: { displayDays: false, displayFormat: "colon" },
    saving: {},
  }),
}));
vi.mock("@/features/settings/general/erogamescapeUpdate", () => ({
  trackErogamescapeOperation: (operation: () => Promise<unknown>) => operation(),
}));
vi.mock("../../src/features/games/GameLinkDialog", () => ({
  GameLinkDialog: ({ gameId }: { gameId: string }) => <p>{`link ${gameId}`}</p>,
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
  mocks.linkOnRegistration = false;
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
    if (command === "first_version_question") return null;
    throw new Error(`Unexpected command: ${command}`);
  });
}

it.each([true, false])("registers a game without asking for its title, with linking offered: %s", async (offered) => {
  mocks.linkOnRegistration = offered;
  respond({ confirm_provisional_game: () => "registered-id" });
  await act(async () => root.render(<ProvisionalGames />));
  expect(document.body.textContent).toContain(game.executablePath);
  expect(document.body.textContent).toContain("home.provisional.titleMatch.window");

  await click("home.provisional.register");
  expect(mocks.invoke).toHaveBeenCalledWith("confirm_provisional_game", {
    gameId: "game-id",
    title: "Game",
    allowUnverified: false,
  });
  expect(document.body.querySelector("input")).toBeNull();
  expect(document.body.textContent!.includes("link registered-id")).toBe(offered);
});

it.each([true, false])("asks whether to take snapshots of a new game's box, accepted: %s", async (accepted) => {
  mocks.linkOnRegistration = true;
  respond({
    confirm_provisional_game: () => "registered-id",
    first_version_question: ({ gameId }) => (gameId === "registered-id" ? "BoxA" : null),
    plan_first_version: () => null,
  });
  await act(async () =>
    root.render(
      <>
        <ProvisionalGames />
        <FirstVersionDialog />
      </>,
    ),
  );
  await click("home.provisional.register");
  expect(document.body.textContent).toContain("games.boxSnapshots.firstVersionTitle");
  // The link dialog waits until this is answered.
  expect(document.body.textContent).not.toContain("link registered-id");

  await click(accepted ? "games.boxSnapshots.firstVersionSave" : "games.boxSnapshots.firstVersionSkip");
  expect(mocks.invoke.mock.calls.some(([command]) => command === "plan_first_version")).toBe(accepted);
  if (accepted) expect(mocks.invoke).toHaveBeenCalledWith("plan_first_version", { gameId: "registered-id" });
  expect(document.body.textContent).toContain("link registered-id");
});

it("registers a game with an unknown Sandboxie only once that is accepted", async () => {
  mocks.linkOnRegistration = true;
  respond({
    confirm_provisional_game: ({ allowUnverified }) => {
      if (!allowUnverified) throw "sandboxie_detection_error";
      return "registered-id";
    },
  });
  await act(async () => root.render(<ProvisionalGames />));
  await click("home.provisional.register");
  expect(document.body.textContent).toContain("home.sandboxieDetectionDescription");
  expect(document.body.textContent).not.toContain("link registered-id");

  await click("home.sandboxieRegisterNormal");
  expect(mocks.invoke).toHaveBeenCalledWith("confirm_provisional_game", {
    gameId: "game-id",
    title: "Game",
    allowUnverified: true,
  });
  expect(document.body.textContent).not.toContain("home.sandboxieDetectionDescription");
  expect(document.body.textContent).toContain("link registered-id");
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

it("shows in the list why a game could not be registered, until another action", async () => {
  respond({
    confirm_provisional_game: () => {
      throw "duplicate";
    },
  });
  await act(async () => root.render(<ProvisionalGames />));
  await click("home.provisional.register");
  expect(container.querySelector("li")!.textContent).toContain("home.provisional.errors.duplicate");

  await click("home.provisional.dismiss");
  expect(document.body.textContent).not.toContain("home.provisional.errors.duplicate");
});
