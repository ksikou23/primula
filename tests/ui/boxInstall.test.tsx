// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GameFileRegistration } from "../../src/features/games/GameFileRegistration";
import { requestGameFileRegistration } from "../../src/features/games/gameFileRequests";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t, i18n: { language: "en" } }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({
    values: { erogamescapeOnRegistration: false },
    sandboxie: { enabled: true, archiveFolder: "C:\\Snapshots" },
    saving: {},
  }),
}));
vi.mock("@/features/settings/general/erogamescapeUpdate", () => ({
  trackErogamescapeOperation: (operation: () => Promise<unknown>) => operation(),
}));

const game = {
  executablePath: "C:\\Sandbox\\Title\\drive\\C\\Games\\Title\\game.exe",
  virtualPath: "C:\\Games\\Title\\game.exe",
  title: "Title",
  likely: true,
};
let container: HTMLDivElement;
let root: Root;
let running: boolean;
let handlers: Record<string, () => unknown>;

beforeEach(async () => {
  vi.useFakeTimers();
  running = true;
  handlers = {
    inspect_game_file: () => ({ executablePath: "C:\\Disc\\setup.exe", title: "Title", shortcutArguments: false }),
    suggest_box_name: () => "Title",
    start_box_install: () => null,
    is_box_install_running: () => running,
    list_installed_executables: () => [game, { ...game, executablePath: "other", title: "Other", likely: false }],
    register_installed_game: () => "game-id",
    create_box_snapshot: () => null,
    stop_box_install: () => null,
    try_installed_executable: () => null,
    plan_first_version: () => null,
    notify_box_operation: () => null,
  };
  mocks.invoke.mockReset().mockImplementation(async (command: string) => {
    if (!(command in handlers)) throw new Error(`Unexpected command: ${command}`);
    return handlers[command]();
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => root.render(<GameFileRegistration />));
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

async function click(label: string) {
  const button = [...document.body.querySelectorAll("button")].find((item) => item.textContent === label);
  if (!button) throw new Error(`No button: ${label}`);
  await act(async () => button.click());
}

async function startInstall() {
  await act(async () => requestGameFileRegistration(["C:\\Disc\\setup.exe"]));
  await act(async () => vi.advanceTimersByTimeAsync(0));
  await click("games.boxInstall.start");
}

function called(command: string) {
  return mocks.invoke.mock.calls.filter(([name]) => name === command);
}

it("installs in a new box, registers the game once the installer ends and saves the box", async () => {
  await startInstall();
  expect(mocks.invoke).toHaveBeenCalledWith("start_box_install", { path: "C:\\Disc\\setup.exe", boxName: "Title" });
  await act(async () => vi.advanceTimersByTimeAsync(10_000));
  expect(called("list_installed_executables")).toHaveLength(0);

  // Another program taking over shortly after does not end the wait.
  running = false;
  await act(async () => vi.advanceTimersByTimeAsync(2000));
  running = true;
  await act(async () => vi.advanceTimersByTimeAsync(4000));
  expect(called("list_installed_executables")).toHaveLength(0);

  running = false;
  await act(async () => vi.advanceTimersByTimeAsync(8000));
  expect(called("list_installed_executables")).toHaveLength(1);
  await click("home.registerGame");
  expect(mocks.invoke).toHaveBeenCalledWith("register_installed_game", {
    boxName: "Title",
    path: game.executablePath,
    title: "Title",
  });
  expect(mocks.invoke).toHaveBeenCalledWith("create_box_snapshot", {
    gameId: "game-id",
    label: "games.boxInstall.versionLabel",
  });
  expect(document.body.textContent).toContain("home.registered");
});

it("does not move on before any program was seen, but does when told", async () => {
  running = false;
  await startInstall();
  await act(async () => vi.advanceTimersByTimeAsync(20_000));
  expect(called("list_installed_executables")).toHaveLength(0);
  await click("games.boxInstall.finished");
  expect(called("list_installed_executables")).toHaveLength(1);
});

it("tries out the chosen executable before registering", async () => {
  await startInstall();
  await click("games.boxInstall.finished");
  await act(async () => document.body.querySelectorAll<HTMLInputElement>('[name="box-executable"]')[1].click());
  await click("games.boxInstall.try");
  expect(mocks.invoke).toHaveBeenCalledWith("try_installed_executable", { boxName: "Title", path: "other" });
  expect(called("register_installed_game")).toHaveLength(0);
});

it("plans the first version when the box cannot be saved now", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handlers.create_box_snapshot = () => Promise.reject("disk_full");
  await startInstall();
  await click("games.boxInstall.finished");
  await click("home.registerGame");
  expect(mocks.invoke).toHaveBeenCalledWith("plan_first_version", { gameId: "game-id" });
});

it.each([true, false])("gives up the installation, deleting the box only when asked (%s)", async (remove) => {
  await startInstall();
  await click("games.boxInstall.stop");
  await click(remove ? "games.boxInstall.deleteBox" : "games.boxInstall.keepBox");
  expect(mocks.invoke).toHaveBeenCalledWith("stop_box_install", { boxName: "Title", deleteBox: remove });
  expect(document.body.textContent).not.toContain("games.boxInstall.stopTitle");
  // Another file can be registered again.
  await act(async () => requestGameFileRegistration(["C:\\Disc\\setup.exe"]));
  expect(called("inspect_game_file")).toHaveLength(2);
});

it("keeps the form when the installer cannot be started", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handlers.start_box_install = () => Promise.reject("box_name_used");
  await startInstall();
  expect(document.body.textContent).toContain("games.boxInstall.errors.box_name_used");
  expect(document.body.textContent).toContain("games.boxInstall.start");
});
