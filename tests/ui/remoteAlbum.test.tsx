// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RemoteAlbum } from "../../src/features/remote/RemoteAlbum";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options && "percent" in options ? `${key}:${String(options.percent)}` : key,
    i18n: { language: "en", resolvedLanguage: "en" },
  }),
}));

type RequestBody = { name?: string; preview?: boolean; offset?: number };

const preview = "data:image/jpeg;base64,cHJldmlldw==";
const thumbnail = "data:image/jpeg;base64,dGh1bWI=";
const shots = [
  { name: "20260101-120001.png", modifiedAt: 2 },
  { name: "20260101-120000.png", modifiedAt: 1 },
];

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  // Every thumbnail is in view at once.
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(private readonly callback: (entries: { isIntersecting: boolean }[]) => void) {}
      observe() {
        this.callback([{ isIntersecting: true }]);
      }
      disconnect() {}
    },
  );
  // A touch device unless a test says otherwise; jsdom itself reports a mouse.
  vi.stubGlobal("matchMedia", () => ({ matches: false }));
  URL.createObjectURL = vi.fn(() => "blob:original");
  URL.revokeObjectURL = vi.fn();
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function backend(fileParts: string[] = ["AQI=", "Aw=="]) {
  return vi.fn(async (path: string, body: RequestBody) => {
    if (path === "/api/games/screenshots") return { screenshots: shots };
    if (path === "/api/games/screenshots/image") return { image: body.preview ? preview : thumbnail };
    if (path === "/api/games/screenshots/file") {
      const index = body.offset === 0 ? 0 : 1;
      return { data: fileParts[index], size: 3 };
    }
    throw new Error(`Unexpected ${path}`);
  });
}

function buttonNamed(name: string) {
  return [...container.querySelectorAll("button, a")].find(
    (element) => element.getAttribute("aria-label") === name || element.textContent === name,
  ) as HTMLElement | undefined;
}

async function settle() {
  for (let i = 0; i < 5; i++) await act(async () => {});
}

it("lists the games with screenshots and then the chosen game's", async () => {
  const request = backend();
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[{ gameId: "game-1", title: "Title", pcName: "PC-B", count: 2, image: null }]}
        target={null}
        request={request}
        onClose={() => {}}
      />,
    ),
  );
  expect(container.textContent).toContain("Title");
  expect(container.textContent).toContain("PC-B");
  expect(request).not.toHaveBeenCalled();

  await act(async () => buttonNamed("remote.album.openGame")!.click());
  await settle();
  expect(request).toHaveBeenCalledWith("/api/games/screenshots", { gameId: "game-1" });
  const images = [...container.querySelectorAll(".remote-album-thumbnail img")];
  expect(images.map((image) => image.getAttribute("src"))).toEqual([thumbnail, thumbnail]);
  // Thumbnails are asked for one after another.
  expect(
    request.mock.calls.filter(([path]) => path === "/api/games/screenshots/image").map(([, body]) => body.name),
  ).toEqual(shots.map((shot) => shot.name));

  // Going back shows the games again.
  await act(async () => buttonNamed("remote.album.backToGames")!.click());
  expect(container.querySelector(".remote-album-grid")).toBeNull();
});

it("shows the streamed game's screenshots alone and saves the original in parts", async () => {
  const request = backend();
  const onClose = vi.fn();
  await act(async () =>
    root.render(
      <RemoteAlbum open games={[]} target={{ gameId: "game-1", title: "Title" }} request={request} onClose={onClose} />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  expect(container.querySelector(".remote-album-stage img")?.getAttribute("src")).toBe(preview);
  expect(buttonNamed("screenshots.newer")).toHaveProperty("disabled", true);

  await act(async () => buttonNamed("remote.album.save")!.click());
  await settle();
  expect(request).toHaveBeenCalledWith("/api/games/screenshots/file", {
    gameId: "game-1",
    name: shots[0].name,
    offset: 0,
  });
  expect(request).toHaveBeenCalledWith("/api/games/screenshots/file", {
    gameId: "game-1",
    name: shots[0].name,
    offset: 2,
  });
  const file = (URL.createObjectURL as ReturnType<typeof vi.fn>).mock.calls[0][0] as File;
  expect(file.name).toBe(shots[0].name);
  expect([...new Uint8Array(await file.arrayBuffer())]).toEqual([1, 2, 3]);
  // jsdom cannot share files, so the file is offered as a download.
  const link = buttonNamed("remote.album.download") as HTMLAnchorElement;
  expect(link.getAttribute("download")).toBe(shots[0].name);

  await act(async () => buttonNamed("screenshots.older")!.click());
  await settle();
  expect(buttonNamed("remote.album.download")).toBeUndefined();
  expect(container.textContent).toContain("2 / 2");

  // Back closes the album, as it was opened for the game.
  await act(async () => buttonNamed("remote.album.closeImage")!.click());
  await act(async () => buttonNamed("remote.album.close")!.click());
  expect(onClose).toHaveBeenCalled();
});

it("downloads the original with one click when used with a mouse", async () => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(pointer: fine)" }));
  // A PC's browser can share files, but its share sheet cannot save them.
  vi.stubGlobal("navigator", { ...navigator, canShare: () => true, share: vi.fn() });
  const clicked = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  const request = backend();
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={request}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  expect(buttonNamed("remote.album.save")).toBeUndefined();

  await act(async () => (buttonNamed("remote.album.download") as HTMLElement).click());
  await settle();
  expect(clicked).toHaveBeenCalledTimes(1);
  const started = clicked.mock.contexts[0] as HTMLAnchorElement;
  expect(started.getAttribute("href")).toBe("blob:original");
  expect(started.download).toBe(shots[0].name);
  // The shown image is a JPEG copy, so the browser's menu does not offer to save it.
  const menu = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
  container.querySelector(".remote-album-stage img")!.dispatchEvent(menu);
  expect(menu.defaultPrevented).toBe(true);
  // The link stays for downloading it again, and nothing is shared.
  expect((buttonNamed("remote.album.download") as HTMLAnchorElement).getAttribute("download")).toBe(shots[0].name);
  expect(buttonNamed("remote.album.share")).toBeUndefined();
});

it("does not offer a file that changed while it was received", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const request = backend();
  request.mockImplementation(async (path: string, body: RequestBody) => {
    if (path === "/api/games/screenshots") return { screenshots: shots };
    if (path === "/api/games/screenshots/image") return { image: preview };
    return { data: "AQI=", size: body.offset === 0 ? 3 : 4 };
  });
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={request}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  await act(async () => buttonNamed("remote.album.save")!.click());
  await settle();
  expect(container.textContent).toContain("remote.album.saveError");
  expect(buttonNamed("remote.album.download")).toBeUndefined();
});

function pointer(target: Element, type: string, pointerId: number, x: number, timeStamp: number, y = 100) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y });
  Object.defineProperties(event, {
    pointerId: { value: pointerId },
    isPrimary: { value: pointerId === 1 },
    timeStamp: { value: timeStamp },
  });
  target.dispatchEvent(event);
}

async function tap(target: Element, x: number, timeStamp: number) {
  await act(async () => {
    pointer(target, "pointerdown", 1, x, timeStamp);
    pointer(target, "pointerup", 1, x, timeStamp + 50);
  });
}

it("zooms with a double tap, also after a pinch that began on the side buttons", async () => {
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={backend()}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const stage = container.querySelector(".remote-album-stage")!;
  const zoom = () => (container.querySelector(".remote-album-zoom") as HTMLElement).style.transform;
  const image = container.querySelector(".remote-album-zoom img")!;

  await tap(image, 100, 1000);
  await tap(image, 100, 1200);
  expect(zoom()).toContain("scale(2.5)");
  expect(stage.hasAttribute("data-zoomed")).toBe(true);
  await tap(image, 100, 2000);
  await tap(image, 100, 2200);
  expect(zoom()).toContain("scale(1)");

  // Two fingers on the side buttons pinch out; the buttons stay in place, so lifting them is seen.
  const left = container.querySelector(".remote-album-side-left")!;
  const right = container.querySelector(".remote-album-side-right")!;
  await act(async () => {
    pointer(left, "pointerdown", 1, 10, 3000);
    pointer(right, "pointerdown", 2, 30, 3000);
    pointer(right, "pointermove", 2, 90, 3050);
    pointer(left, "pointerup", 1, 10, 3100);
    pointer(right, "pointerup", 2, 90, 3100);
  });
  expect(stage.hasAttribute("data-zoomed")).toBe(true);
  await tap(image, 100, 4000);
  await tap(image, 100, 4200);
  expect(zoom()).toContain("scale(1)");
});

it("swipes to the next image only while it is not zoomed", async () => {
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={backend()}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const image = () => container.querySelector(".remote-album-zoom img")!;
  const swipe = async (from: number, to: number, timeStamp: number, down = 0) => {
    await act(async () => {
      pointer(image(), "pointerdown", 1, from, timeStamp);
      pointer(image(), "pointermove", 1, to, timeStamp + 50, 100 + down);
      pointer(image(), "pointerup", 1, to, timeStamp + 100, 100 + down);
    });
    await settle();
  };

  await swipe(300, 200, 1000);
  expect(container.textContent).toContain("2 / 2");
  await swipe(200, 300, 2000);
  expect(container.textContent).toContain("1 / 2");
  // A short move is not a swipe.
  await swipe(300, 270, 3000);
  expect(container.textContent).toContain("1 / 2");
  // A thumb's slanted swipe counts, but a mostly vertical one does not.
  await swipe(300, 200, 3500, 120);
  expect(container.textContent).toContain("2 / 2");
  await swipe(200, 300, 3700, 160);
  expect(container.textContent).toContain("2 / 2");
  await swipe(200, 300, 3900, -120);
  expect(container.textContent).toContain("1 / 2");

  // Zoomed, the drag moves the image instead.
  await tap(image(), 100, 4000);
  await tap(image(), 100, 4200);
  await swipe(300, 200, 5000);
  expect(container.textContent).toContain("1 / 2");
});

it("shows the game's other images in a strip over the image", async () => {
  const request = backend();
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-2", title: "Title" }}
        request={request}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const strip = () => [...container.querySelectorAll(".remote-album-strip .remote-album-thumbnail")];
  expect(strip()).toHaveLength(2);
  expect(strip().map((item) => item.getAttribute("aria-current"))).toEqual(["true", null]);
  expect(strip().map((item) => item.querySelector("img")?.getAttribute("src"))).toEqual([thumbnail, thumbnail]);
  // The list and the strip share each thumbnail.
  expect(
    request.mock.calls.filter(([path, body]) => path === "/api/games/screenshots/image" && !body.preview),
  ).toHaveLength(2);

  await act(async () => (strip()[1] as HTMLElement).click());
  await settle();
  expect(container.textContent).toContain("2 / 2");
  expect(strip().map((item) => item.getAttribute("aria-current"))).toEqual([null, "true"]);
});

it("waits after a finger's tap on a side so that a double tap there zooms instead of moving twice", async () => {
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={backend()}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const right = () => container.querySelector(".remote-album-side-right")!;
  const touch = async (x: number, timeStamp: number) => {
    await act(async () => {
      pointer(right(), "pointerdown", 1, x, timeStamp);
      pointer(right(), "pointerup", 1, x, timeStamp + 50);
      right().dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });
  };
  const wait = () => act(() => new Promise((resolve) => setTimeout(resolve, 350)));

  await touch(500, 1000);
  await touch(500, 1200);
  await wait();
  expect(container.textContent).toContain("1 / 2");
  expect(container.querySelector(".remote-album-stage")!.hasAttribute("data-zoomed")).toBe(true);
  await touch(500, 2000);
  await touch(500, 2200);
  await wait();
  expect(container.querySelector(".remote-album-stage")!.hasAttribute("data-zoomed")).toBe(false);

  await touch(500, 3000);
  expect(container.textContent).toContain("1 / 2");
  await wait();
  await settle();
  expect(container.textContent).toContain("2 / 2");

  // A mouse's click, or a key's, moves at once.
  await act(async () => (container.querySelector(".remote-album-side-left") as HTMLElement).click());
  await settle();
  expect(container.textContent).toContain("1 / 2");
});

it("reads the images on either side ahead and shows them at once", async () => {
  const request = backend();
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-3", title: "Title" }}
        request={request}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const previewsOf = () =>
    request.mock.calls
      .filter(([path, body]) => path === "/api/games/screenshots/image" && body.preview)
      .map(([, body]) => body.name);
  expect(previewsOf()).toEqual([shots[0].name, shots[1].name]);

  // The next one is there before any answer.
  await act(async () => (container.querySelector(".remote-album-side-right") as HTMLElement).click());
  expect(container.querySelector(".remote-album-zoom img")?.getAttribute("src")).toBe(preview);
  await settle();
  await act(async () => (container.querySelector(".remote-album-side-left") as HTMLElement).click());
  await settle();
  expect(previewsOf()).toEqual([shots[0].name, shots[1].name]);
});

it("changes the columns with two fingers or Ctrl and the wheel, and keeps them for the next time", async () => {
  localStorage.removeItem("primula.remote.albumColumns");
  const show = () =>
    act(async () =>
      root.render(
        <RemoteAlbum
          open
          games={[]}
          target={{ gameId: "game-1", title: "Title" }}
          request={backend()}
          onClose={() => {}}
        />,
      ),
    );
  await show();
  await settle();
  const grid = () => container.querySelector(".remote-album-grid") as HTMLElement;
  // Until changed, the screen's width decides.
  expect(grid().dataset.columns).toBeUndefined();

  const touch = (type: string, points: [number, number][], target: Element = grid()) => {
    const event = new Event(type, { bubbles: true, cancelable: true });
    Object.defineProperty(event, "touches", { value: points.map(([x, y]) => ({ clientX: x, clientY: y })) });
    target.dispatchEvent(event);
    return event;
  };
  // The page itself does not zoom while the list is shown.
  expect(document.documentElement.style.touchAction).toBe("pan-x pan-y");
  // Spreading two fingers makes the images larger, fewer to a row; jsdom lays out nothing, so two are taken as shown.
  await act(async () => {
    touch("touchstart", [
      [100, 100],
      [200, 100],
    ]);
    const move = touch("touchmove", [
      [80, 100],
      [220, 100],
    ]);
    expect(move.defaultPrevented).toBe(true);
    touch("touchend", []);
  });
  expect(grid().dataset.columns).toBe("1");

  // Ctrl and the wheel make them smaller, more to a row; the wheel alone scrolls.
  const wheel = (deltaY: number, ctrlKey: boolean) => {
    const event = new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY, ctrlKey });
    grid().dispatchEvent(event);
    return event;
  };
  await act(async () => {
    expect(wheel(100, false).defaultPrevented).toBe(false);
  });
  expect(grid().dataset.columns).toBe("1");
  await act(async () => {
    expect(wheel(100, true).defaultPrevented).toBe(true);
    wheel(100, true);
  });
  expect(grid().dataset.columns).toBe("3");

  // Below a short list, where there are no images, it works the same.
  await act(async () => {
    touch(
      "touchstart",
      [
        [100, 100],
        [200, 100],
      ],
      document.body,
    );
    touch(
      "touchmove",
      [
        [80, 100],
        [220, 100],
      ],
      document.body,
    );
    touch("touchend", [], document.body);
  });
  expect(grid().dataset.columns).toBe("2");

  // On an opened image, two fingers zoom it instead.
  await act(async () => (container.querySelector(".remote-album-thumbnail") as HTMLElement).click());
  await settle();
  const stage = container.querySelector(".remote-album-stage")!;
  await act(async () => {
    touch(
      "touchstart",
      [
        [100, 100],
        [200, 100],
      ],
      stage,
    );
    touch(
      "touchmove",
      [
        [80, 100],
        [220, 100],
      ],
      stage,
    );
    touch("touchend", [], stage);
  });
  expect(grid().dataset.columns).toBe("2");

  await act(async () => root.unmount());
  expect(document.documentElement.style.touchAction).toBe("");
  root = createRoot(container);
  await show();
  await settle();
  expect(grid().dataset.columns).toBe("2");
  localStorage.removeItem("primula.remote.albumColumns");
});

it("does not show the images wider than their thumbnails allow, even when turned", async () => {
  let resized: (width: number) => void = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: (entries: { contentRect: { width: number } }[]) => void) {
        resized = (width) => callback([{ contentRect: { width } }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  // Chosen on a phone held upright.
  localStorage.setItem("primula.remote.albumColumns", "1");
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={backend()}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  const grid = () => container.querySelector(".remote-album-grid") as HTMLElement;
  await act(async () => resized(380));
  expect(grid().dataset.columns).toBe("1");
  // Held sideways, one image would be too wide.
  await act(async () => resized(800));
  expect(grid().dataset.columns).toBe("2");
  // A tablet held sideways.
  await act(async () => resized(1150));
  expect(grid().dataset.columns).toBe("3");
  await act(async () => resized(380));
  expect(grid().dataset.columns).toBe("1");
  localStorage.removeItem("primula.remote.albumColumns");
});

it("does not show the images narrower than a phone can make out, even when turned", async () => {
  let resized: (width: number) => void = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: (entries: { contentRect: { width: number } }[]) => void) {
        resized = (width) => callback([{ contentRect: { width } }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  // Chosen on a tablet held sideways.
  localStorage.setItem("primula.remote.albumColumns", "8");
  await act(async () =>
    root.render(
      <RemoteAlbum
        open
        games={[]}
        target={{ gameId: "game-1", title: "Title" }}
        request={backend()}
        onClose={() => {}}
      />,
    ),
  );
  await settle();
  const grid = () => container.querySelector(".remote-album-grid") as HTMLElement;
  await act(async () => resized(1150));
  expect(grid().dataset.columns).toBe("8");
  // A phone held upright shows four at most.
  await act(async () => resized(360));
  expect(grid().dataset.columns).toBe("4");

  // Ctrl and the wheel go no further there.
  Object.defineProperty(grid(), "clientWidth", { value: 360 });
  await act(async () => {
    grid().dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY: 100, ctrlKey: true }));
  });
  expect(grid().dataset.columns).toBe("4");
  expect(localStorage.getItem("primula.remote.albumColumns")).toBe("8");
  localStorage.removeItem("primula.remote.albumColumns");
});
