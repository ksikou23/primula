// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GameFileRegistration } from "../../src/features/games/GameFileRegistration";
import { requestGameFileRegistration, takeFileDrops } from "../../src/features/games/gameFileRequests";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  t: (key: string) => key,
  dragDrop: undefined as ((event: { payload: { type: string; paths?: string[] } }) => void) | undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: typeof mocks.dragDrop) => {
      mocks.dragDrop = handler;
      return () => {};
    },
  }),
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ values: { erogamescapeOnRegistration: false }, saving: {} }),
}));
vi.mock("@/features/settings/general/erogamescapeUpdate", () => ({
  trackErogamescapeOperation: (operation: () => Promise<unknown>) => operation(),
}));

let container: HTMLDivElement;
let root: Root;

beforeEach(async () => {
  mocks.invoke.mockReset();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => root.render(<GameFileRegistration />));
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

it("registers a dropped shortcut's executable under the title entered", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "inspect_game_file")
      return { executablePath: "C:\\Games\\game.exe", title: "Game", shortcutArguments: true };
    if (command === "register_game_file") return "game-id";
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => mocks.dragDrop!({ payload: { type: "drop", paths: ["C:\\Desktop\\Game.lnk"] } }));

  expect(mocks.invoke).toHaveBeenCalledWith("inspect_game_file", { path: "C:\\Desktop\\Game.lnk" });
  expect(document.body.textContent).toContain("C:\\Games\\game.exe");
  expect(document.body.textContent).toContain("home.gameFile.argumentsIgnored");
  const input = document.body.querySelector("input")!;
  expect(input.value).toBe("Game");

  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  await act(async () => {
    setValue.call(input, "Renamed");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await act(async () => document.body.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());

  expect(mocks.invoke).toHaveBeenCalledWith("register_game_file", {
    path: "C:\\Desktop\\Game.lnk",
    title: "Renamed",
  });
  expect(document.body.textContent).toContain("home.registered");
});

it("reports files it cannot register without registering them", async () => {
  mocks.invoke.mockRejectedValue("shortcut_target_unsupported");
  await act(async () => requestGameFileRegistration(["C:\\Desktop\\Store game.lnk"]));
  expect(document.body.textContent).toContain("home.gameFile.errors.shortcut_target_unsupported");

  await act(async () => requestGameFileRegistration(["C:\\a.exe", "C:\\b.exe"]));
  expect(document.body.textContent).toContain("home.gameFile.errors.multiple_files");
  expect(mocks.invoke).toHaveBeenCalledTimes(1);
});

it("leaves dropped files to a dialog that takes them while it is open", async () => {
  const taker = { onDragging: vi.fn(), onDrop: vi.fn() };
  const release = takeFileDrops(taker);
  await act(async () => mocks.dragDrop!({ payload: { type: "enter", paths: ["C:\\Clear"] } }));
  expect(taker.onDragging).toHaveBeenLastCalledWith(true);
  expect(document.body.textContent).not.toContain("home.gameFile.dropHint");
  await act(async () => mocks.dragDrop!({ payload: { type: "drop", paths: ["C:\\Clear"] } }));
  expect(taker.onDragging).toHaveBeenLastCalledWith(false);
  expect(taker.onDrop).toHaveBeenCalledWith(["C:\\Clear"]);
  expect(mocks.invoke).not.toHaveBeenCalled();
  release();
  await act(async () => mocks.dragDrop!({ payload: { type: "enter" } }));
  expect(document.body.textContent).toContain("home.gameFile.dropHint");
});
