// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ScreenshotGallery } from "../../src/features/screenshots/ScreenshotGallery";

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

const folder = "C:\\Pictures\\Primula\\Title";
const shots = Array.from({ length: 10 }, (_, index) => ({
  path: `${folder}\\20260101-12000${index}.png`,
  modifiedAt: Date.UTC(2026, 0, 1, 12, 0, 10 - index),
}));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  // Every thumbnail is in view.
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
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  document.body.innerHTML = "";
  mocks.invoke.mockReset();
  vi.unstubAllGlobals();
});

function mockBackend(list: { folder: string | null; screenshots: typeof shots }) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_screenshots") return list;
    if (command === "get_screenshot_thumbnail" || command === "read_screenshot") return new ArrayBuffer(4);
    return undefined;
  });
}

const buttonNamed = (text: string) =>
  Array.from(document.querySelectorAll("button")).find((button) => button.textContent === text);

it("shows nothing until a screenshot has been taken", async () => {
  mockBackend({ folder: null, screenshots: [] });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  expect(container.innerHTML).toBe("");
});

it("shows the newest screenshots first and all of them when asked", async () => {
  mockBackend({ folder, screenshots: shots });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  expect(container.querySelector("h2")!.textContent).toContain("screenshots.count:10");
  expect(container.querySelectorAll("li")).toHaveLength(8);
  expect(container.querySelectorAll("li img")).toHaveLength(8);
  expect(mocks.invoke).toHaveBeenCalledWith("get_screenshot_thumbnail", { gameId: "game", path: shots[0].path });

  // The last one shown stands for the other three and shows them instead of opening.
  const rest = buttonNamed("screenshots.moreCount:3")!;
  expect(rest.getAttribute("aria-label")).toBe("screenshots.showMore:3");
  await act(async () => rest.click());
  expect(container.querySelectorAll("li")).toHaveLength(10);
  expect(document.querySelector('[role="dialog"]')).toBeNull();
  expect(buttonNamed("screenshots.moreCount:3")).toBeUndefined();

  await act(async () => buttonNamed("screenshots.showFewer")!.click());
  expect(container.querySelectorAll("li")).toHaveLength(8);
});

it("opens a screenshot, moves between them and moves one to the Recycle Bin", async () => {
  mockBackend({ folder, screenshots: shots });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  await act(async () => container.querySelector<HTMLButtonElement>("li button")!.click());
  expect(mocks.invoke).toHaveBeenCalledWith("read_screenshot", { gameId: "game", path: shots[0].path });
  expect(document.body.textContent).toContain("1 / 10");

  const popup = document.querySelector<HTMLElement>('[role="dialog"]')!;
  await act(async () => {
    popup.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
  });
  expect(document.body.textContent).toContain("2 / 10");
  expect(mocks.invoke).toHaveBeenCalledWith("read_screenshot", { gameId: "game", path: shots[1].path });

  // Asked first; cancelling keeps it.
  const confirmButton = (text: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')).find(
      (button) => button.textContent === text,
    );
  await act(async () => buttonNamed("screenshots.delete")!.click());
  expect(document.body.textContent).toContain("screenshots.deleteConfirmTitle");
  await act(async () => confirmButton("common.cancel")!.click());
  expect(mocks.invoke).not.toHaveBeenCalledWith("delete_screenshot", expect.anything());

  await act(async () => buttonNamed("screenshots.delete")!.click());
  await act(async () => confirmButton("screenshots.delete")!.click());
  expect(mocks.invoke).toHaveBeenCalledWith("delete_screenshot", { gameId: "game", path: shots[1].path });
  expect(document.body.textContent).toContain("3 / 10");
});

it("shows all the screenshots in a strip over the open one", async () => {
  mockBackend({ folder, screenshots: shots });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  await act(async () => container.querySelector<HTMLButtonElement>("li button")!.click());
  const strip = () => Array.from(document.querySelectorAll('[role="dialog"] ul button'));
  expect(strip()).toHaveLength(10);
  expect(strip()[0].getAttribute("aria-current")).toBe("true");

  await act(async () => (strip()[4] as HTMLButtonElement).click());
  expect(document.body.textContent).toContain("5 / 10");
  expect(strip()[4].getAttribute("aria-current")).toBe("true");
  expect(strip()[0].hasAttribute("aria-current")).toBe(false);

  // The list and the strip ask for each thumbnail once.
  const thumbnailCalls = mocks.invoke.mock.calls.filter(([command]) => command === "get_screenshot_thumbnail");
  const paths = thumbnailCalls.map(([, args]) => (args as { path: string }).path);
  expect(new Set(paths).size).toBe(paths.length);
});

it("zooms the open screenshot with the wheel and shows the next one unzoomed", async () => {
  mockBackend({ folder, screenshots: shots });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  await act(async () => container.querySelector<HTMLButtonElement>("li button")!.click());
  const stage = () =>
    document.querySelector('[role="dialog"] img[alt="screenshots.imageAlt"]')!.closest(".touch-none")!;
  await act(async () => {
    stage()
      .querySelector("img")!
      .dispatchEvent(new WheelEvent("wheel", { deltaY: -100, bubbles: true }));
  });
  expect(stage().hasAttribute("data-zoomed")).toBe(true);
  expect((stage().firstElementChild as HTMLElement).style.transform).toContain("scale(1.2)");

  const popup = document.querySelector<HTMLElement>('[role="dialog"]')!;
  await act(async () => {
    popup.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
  });
  expect(document.body.textContent).toContain("2 / 10");
  expect(stage().hasAttribute("data-zoomed")).toBe(false);
});

it("sets the open screenshot as the wallpaper once asked", async () => {
  mockBackend({ folder, screenshots: shots });
  await act(async () => root.render(<ScreenshotGallery gameId="game" />));
  await act(async () => container.querySelector<HTMLButtonElement>("li button")!.click());
  const confirmButton = (text: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')).find(
      (button) => button.textContent === text,
    );

  await act(async () => buttonNamed("screenshots.wallpaper")!.click());
  expect(document.body.textContent).toContain("screenshots.wallpaperConfirmTitle");
  await act(async () => confirmButton("common.cancel")!.click());
  expect(mocks.invoke).not.toHaveBeenCalledWith("set_screenshot_wallpaper", expect.anything());

  await act(async () => buttonNamed("screenshots.wallpaper")!.click());
  await act(async () => confirmButton("screenshots.wallpaper")!.click());
  expect(mocks.invoke).toHaveBeenCalledWith("set_screenshot_wallpaper", { gameId: "game", path: shots[0].path });
  expect(document.body.textContent).toContain("screenshots.wallpaperSet");
});
