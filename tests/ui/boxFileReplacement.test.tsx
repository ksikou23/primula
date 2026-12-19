// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { BoxFileReplacement } from "../../src/features/games/BoxFileReplacement";
import { fileDropTaker } from "../../src/features/games/gameFileRequests";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), archiveFolder: "C:\\Snapshots" as string | null }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ sandboxie: { enabled: true, archiveFolder: mocks.archiveFolder } }),
}));

const details = { size: 1024, modified: 0 };
const place = {
  source: "C:\\Clear\\save1.dat",
  destination: "drive/C/Title/save1.dat",
  name: "save1.dat",
  folder: "C:\\Title",
  current: details,
  new: details,
  same: false,
  likely: true,
};
const other = { ...place, source: "C:\\Clear\\half\\save1.dat", likely: false };
const added = { ...place, destination: "drive/C/Title/save2.dat", name: "save2.dat", current: null };
const same = { ...place, destination: "drive/C/Title/save3.dat", name: "save3.dat", same: true, likely: false };

let container: HTMLDivElement;
let root: Root;
let handlers: Record<string, () => unknown>;
const onClose = vi.fn();

async function open() {
  await act(async () => root.render(<BoxFileReplacement gameId="game-id" onClose={onClose} />));
}

beforeEach(() => {
  mocks.archiveFolder = "C:\\Snapshots";
  onClose.mockReset();
  handlers = {
    pick_files: () => ["C:\\Clear"],
    find_files_to_replace: () => ({ places: [place, other, added, same], missing: ["Clear\\other.dat"] }),
    replace_box_files: () => null,
  };
  mocks.invoke.mockReset().mockImplementation(async (command: string) => {
    if (!(command in handlers)) throw new Error(`Unexpected command: ${command}`);
    return handlers[command]();
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.restoreAllMocks();
});

function button(label: string) {
  const found = [...document.body.querySelectorAll("button")].find((item) => item.textContent === label);
  if (!found) throw new Error(`No button: ${label}`);
  return found;
}

async function click(label: string) {
  await act(async () => button(label).click());
}

const boxes = () => [...document.body.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')];
const files = () => mocks.invoke.mock.calls.find(([name]) => name === "replace_box_files")?.[1].files;

it("replaces the likely files and tells how to undo it", async () => {
  await open();
  await click("games.boxReplace.pickFolder");
  expect(mocks.invoke).toHaveBeenCalledWith("find_files_to_replace", { gameId: "game-id", paths: ["C:\\Clear"] });
  expect(boxes().map((box) => box.checked)).toEqual([true, false, true, false]);
  expect(boxes()[3].disabled).toBe(true);
  await click("games.boxReplace.replace");
  expect(files()).toEqual([place, added].map(({ source, destination }) => ({ source, destination })));
  expect(document.body.textContent).toContain("games.boxReplace.done");
  await click("common.close");
  expect(onClose).toHaveBeenCalledOnce();
});

it("puts only one file in each place", async () => {
  await open();
  await click("games.boxReplace.pickFiles");
  await act(async () => boxes()[1].click());
  expect(boxes().map((box) => box.checked)).toEqual([false, true, true, false]);
  await act(async () => boxes()[1].click());
  await act(async () => boxes()[2].click());
  expect(button("games.boxReplace.replace").disabled).toBe(true);
});

it("keeps the list when the files cannot be replaced", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handlers.replace_box_files = () => Promise.reject("archive_unavailable");
  await open();
  await click("games.boxReplace.pickFiles");
  await click("games.boxReplace.replace");
  expect(document.body.textContent).toContain("games.boxSnapshots.errors.archive_unavailable");
  expect(boxes()).toHaveLength(4);
});

it("tells when nothing is found, and changes nothing when no file is chosen", async () => {
  handlers.find_files_to_replace = () => ({ places: [], missing: ["save1.dat"] });
  await open();
  await click("games.boxReplace.pickFiles");
  expect(document.body.textContent).toContain("games.boxReplace.nothingFound");
  handlers.pick_files = () => [];
  await click("games.boxReplace.pickFiles");
  expect(mocks.invoke.mock.calls.filter(([name]) => name === "find_files_to_replace")).toHaveLength(1);
});

it("needs the snapshot folder", async () => {
  mocks.archiveFolder = null;
  await open();
  expect(button("games.boxReplace.pickFiles").disabled).toBe(true);
  expect(document.body.textContent).toContain("games.boxSnapshots.errors.archive_folder_not_set");
});

it("takes dropped files while it is open, but not while or after replacing", async () => {
  const searches = () => mocks.invoke.mock.calls.filter(([name]) => name === "find_files_to_replace").length;
  let end: () => void = () => {};
  handlers.replace_box_files = () => new Promise<void>((resolve) => (end = resolve));
  await open();
  const drop = () => act(async () => fileDropTaker()!.onDrop(["C:\\Clear"]));
  await drop();
  expect(mocks.invoke).toHaveBeenCalledWith("find_files_to_replace", { gameId: "game-id", paths: ["C:\\Clear"] });
  expect(boxes()).toHaveLength(4);
  await click("games.boxReplace.replace");
  await drop();
  await act(async () => end());
  await drop();
  expect(searches()).toBe(1);
  await act(async () => root.render(null));
  expect(fileDropTaker()).toBeNull();
});
