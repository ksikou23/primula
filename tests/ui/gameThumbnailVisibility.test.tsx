// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { GameThumbnail } from "../../src/features/games/GameThumbnail";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@/settings", () => ({
  useSettingsSnapshot: () => ({ values: { thumbnailPriority: ["exe"] } }),
}));

class TestIntersectionObserver {
  static instances: TestIntersectionObserver[] = [];
  readonly rootMargin: string;
  target: Element | null = null;
  constructor(
    private callback: (entries: Pick<IntersectionObserverEntry, "isIntersecting">[]) => void,
    options?: IntersectionObserverInit,
  ) {
    this.rootMargin = options?.rootMargin ?? "0px";
    TestIntersectionObserver.instances.push(this);
  }
  observe(target: Element) {
    this.target = target;
  }
  disconnect() {
    this.target = null;
  }
  intersect(isIntersecting: boolean) {
    this.callback([{ isIntersecting }]);
  }
}

afterEach(() => {
  TestIntersectionObserver.instances = [];
  mocks.invoke.mockReset();
  vi.unstubAllGlobals();
});

it("loads only nearby thumbnails, tracks actual visibility, and reloads invalidated images", async () => {
  vi.stubGlobal("IntersectionObserver", TestIntersectionObserver);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_cached_game_thumbnail") {
      return { image: null, failed: false, needsRefresh: false, refreshAfterSeconds: 3600 };
    }
    if (command === "set_thumbnail_priority") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const root = createRoot(document.createElement("div"));
  const render = (revision: string) =>
    root.render(
      <>
        {Array.from({ length: 250 }, (_, index) => (
          <GameThumbnail key={index} gameId={`game-${index}`} revision={revision} deferUntilVisible />
        ))}
      </>,
    );
  const calls = (command: string) => mocks.invoke.mock.calls.filter(([name]) => name === command);
  try {
    await act(async () => render("0"));
    expect(calls("get_cached_game_thumbnail")).toHaveLength(0);
    expect(calls("set_thumbnail_priority")).toHaveLength(0);
    const nearby = TestIntersectionObserver.instances[0];
    expect(nearby.rootMargin).toBe("300px");
    await act(async () => nearby.intersect(true));
    expect(calls("get_cached_game_thumbnail")).toHaveLength(1);
    expect(calls("set_thumbnail_priority").at(-1)?.[1]).toEqual({ gameId: "game-0", priority: 1 });
    const visible = TestIntersectionObserver.instances.find((observer) => observer.rootMargin === "0px")!;
    await act(async () => visible.intersect(true));
    expect(calls("set_thumbnail_priority").at(-1)?.[1]).toEqual({ gameId: "game-0", priority: 2 });
    await act(async () => render("1"));
    expect(calls("get_cached_game_thumbnail")).toHaveLength(2);
    await act(async () => TestIntersectionObserver.instances[1].intersect(true));
    expect(calls("get_cached_game_thumbnail").at(-1)?.[1]).toEqual({ gameId: "game-1" });
    expect(calls("get_cached_game_thumbnail")).toHaveLength(3);
  } finally {
    await act(async () => root.unmount());
  }
});

it("loads immediately outside the deferred list", async () => {
  vi.stubGlobal("IntersectionObserver", TestIntersectionObserver);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_cached_game_thumbnail") {
      return { image: null, failed: false, needsRefresh: false, refreshAfterSeconds: 3600 };
    }
    if (command === "set_thumbnail_priority") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const root = createRoot(document.createElement("div"));
  try {
    await act(async () => root.render(<GameThumbnail gameId="detail" revision="0" />));
    expect(mocks.invoke).toHaveBeenCalledWith("get_cached_game_thumbnail", { gameId: "detail" });
  } finally {
    await act(async () => root.unmount());
  }
});

it("uses a larger portrait tile for compact brand thumbnails", async () => {
  vi.stubGlobal("IntersectionObserver", TestIntersectionObserver);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_cached_game_thumbnail") {
      return { image: null, failed: false, needsRefresh: false, refreshAfterSeconds: 3600 };
    }
    if (command === "set_thumbnail_priority") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<GameThumbnail gameId="brand" revision="0" compact />));
    expect(container.firstElementChild?.className).toContain("h-30 w-20");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
