// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChangeExecutableDialog } from "../../src/features/games/ChangeExecutableDialog";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));

const executable = (name: string) => ({
  executablePath: `C:\\Box\\drive\\C\\Games\\Title\\${name}`,
  virtualPath: `C:\\Games\\Title\\${name}`,
  title: "Title",
  likely: false,
});
const changed = vi.fn();
let change: () => Promise<string>;
let container: HTMLDivElement;
let root: Root;

beforeEach(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  changed.mockReset();
  change = async () => "C:\\Games\\Title\\game.exe";
  mocks.invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === "list_game_executables") return [executable("game.exe"), executable("config.exe")];
    if (command === "change_game_executable") return change();
    throw new Error(`Unexpected command: ${command}`);
  });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () =>
    root.render(
      <ChangeExecutableDialog
        gameId="game-id"
        current={"c:\\games\\title\\CONFIG.exe"}
        onClose={() => {}}
        onChanged={changed}
      />,
    ),
  );
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.restoreAllMocks();
});

function changeButton() {
  return [...document.body.querySelectorAll("button")].find(
    (button) => button.textContent === "games.boxInstall.change",
  )!;
}

async function chooseGame() {
  await act(async () => document.body.querySelector<HTMLInputElement>('[name="box-executable"]')!.click());
}

it("starts at the current executable and changes to another", async () => {
  expect(document.body.textContent).toContain("games.boxInstall.current");
  expect(changeButton().disabled).toBe(true);
  await chooseGame();
  await act(async () => changeButton().click());
  expect(mocks.invoke).toHaveBeenCalledWith("change_game_executable", {
    gameId: "game-id",
    path: executable("game.exe").executablePath,
  });
  expect(changed).toHaveBeenCalledWith("C:\\Games\\Title\\game.exe");
});

it("tells when another game has the executable", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  change = () => Promise.reject("duplicate");
  await chooseGame();
  await act(async () => changeButton().click());
  expect(document.body.textContent).toContain("games.boxInstall.errors.duplicate");
  expect(changed).not.toHaveBeenCalled();
  expect(changeButton().disabled).toBe(false);
});
