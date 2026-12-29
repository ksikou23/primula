// @vitest-environment jsdom
import { act } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { loadSettings, resolveLanguage } from "../../src/features/remote/deviceSettings";
import { RemoteApp } from "../../src/features/remote/RemoteApp";
import type { RemoteConnectionEvents } from "../../src/features/remote/remoteConnection";

const mocks = vi.hoisted(() => ({
  connect: vi.fn(),
  t: (key: string) => key,
  thumbnails: new Map<string, unknown>(),
  requestWindowFullscreen: vi.fn(),
  requestWindowClose: vi.fn(),
}));
vi.mock("../../src/features/remote/primulaWindow", () => ({
  requestWindowFullscreen: mocks.requestWindowFullscreen,
  requestWindowClose: mocks.requestWindowClose,
}));
vi.mock("../../src/features/remote/thumbnailStore", () => ({
  readStoredThumbnail: async (gameId: string) => mocks.thumbnails.get(gameId),
  storeThumbnail: async (gameId: string, thumbnail: object) => void mocks.thumbnails.set(gameId, thumbnail),
  removeStoredThumbnail: async (gameId: string) => void mocks.thumbnails.delete(gameId),
  retainStoredThumbnails: async (gameIds: ReadonlySet<string>) => {
    for (const gameId of mocks.thumbnails.keys()) if (!gameIds.has(gameId)) mocks.thumbnails.delete(gameId);
  },
  clearStoredThumbnails: async () => mocks.thumbnails.clear(),
}));
vi.mock("../../src/features/remote/remoteConnection", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../src/features/remote/remoteConnection")>()),
  connectRemote: mocks.connect,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));

class FakeMediaStream {
  private readonly tracks: MediaStreamTrack[] = [];
  getTracks() {
    return [];
  }
  getAudioTracks() {
    return this.tracks.filter((track) => track.kind === "audio");
  }
  addTrack(track: MediaStreamTrack) {
    this.tracks.push(track);
  }
}

/** The session fields of a device that does not ask for a passkey. */
const unlocked = { locked: false, passkeyRegistration: false, device: { unlock: "none" } };

function successResponse(
  streamAvailable = true,
  streamEndReason: "window_closed" | "stopped" | "failed" | null = null,
  streamIdle = false,
) {
  return {
    ok: true,
    status: 200,
    json: async () => ({
      ...unlocked,
      streamAvailable,
      streamEndReason,
      streamIdle,
      switchedStreamIds: [],
      status: "inactive",
      games: [],
      more: false,
      streamGameId: null,
      image: null,
    }),
  };
}

function button(container: HTMLElement, key: string): HTMLButtonElement {
  const result = [...container.querySelectorAll("button")].find(
    (item) => item.textContent === key || item.getAttribute("aria-label") === key,
  );
  if (!result) throw new Error(`Missing button: ${key}`);
  return result;
}

function gameCover(container: HTMLElement): HTMLButtonElement {
  const result = container.querySelector<HTMLButtonElement>(".remote-game-cover");
  if (!result) throw new Error("Missing game cover");
  return result;
}

function change(input: HTMLInputElement, value: string) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function pointer(
  target: HTMLElement,
  type: string,
  id: number,
  x: number,
  y: number,
  kind = "touch",
  button = 0,
  buttons = 0,
) {
  const event = new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, button, buttons });
  Object.defineProperty(event, "pointerId", { value: id });
  Object.defineProperty(event, "pointerType", { value: kind });
  target.dispatchEvent(event);
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  mocks.connect.mockReset();
  mocks.requestWindowFullscreen.mockReset();
  mocks.requestWindowClose.mockReset();
  localStorage.clear();
  sessionStorage.clear();
});

it.each([401, 503])("keeps page reload available when session checking returns %s", async (status) => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false, status }));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(button(container, "remote.reloadPage").disabled).toBe(false);
    expect(container.textContent).toContain(status === 401 ? "remote.pairTitle" : "remote.sessionError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([false, true])(
  "asks for the passkey again when the app starts but not when the page loads again (loaded again: %s)",
  async (loadedAgain) => {
    if (loadedAgain) sessionStorage.setItem("primula-remote-started", "1");
    const paths: string[] = [];
    const fetchMock = vi.fn(async (path: string) => {
      paths.push(path);
      if (path === "/api/unlock/lock") return { ok: true, status: 200, json: async () => ({}) };
      if (path === "/api/unlock/options") return { ok: false, status: 503, json: async () => ({}) };
      const response = successResponse(false);
      return {
        ...response,
        json: async () => ({ ...(await response.json()), device: { unlock: "passkey", background_lock_seconds: 60 } }),
      };
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.spyOn(console, "error").mockImplementation(() => {});
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      expect(paths.includes("/api/unlock/lock")).toBe(!loadedAgain);
      expect(container.textContent?.includes("remote.lockTitle")).toBe(!loadedAgain);
      expect(sessionStorage.getItem("primula-remote-started")).toBe("1");
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("shows the list before another PC tells about its stream, then asks about it at once", async () => {
  let answer = (_response: object) => {};
  const bodies: unknown[] = [];
  const fetchMock = vi.fn(async (path: string, init: RequestInit) => {
    if (path !== "/api/session") return successResponse(false);
    bodies.push(JSON.parse(init.body as string));
    if (bodies.length > 1) return new Promise<object>((resolve) => (answer = resolve));
    const response = successResponse(false);
    return { ...response, json: async () => ({ ...(await response.json()), streamPending: true }) };
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.textContent).not.toContain("remote.checking");
    await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
    expect(bodies).toEqual([{ skipPeer: true }, {}]);
    expect(container.querySelector(".remote-stream-button")).toBeNull();
    await act(async () => answer(successResponse(true)));
    expect(container.querySelector(".remote-stream-button")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("launches once, waits for the game window, and connects after streaming starts", async () => {
  vi.useFakeTimers();
  let running = false;
  let available = false;
  let starts = 0;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(available);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/games/launch") running = true;
    if (path === "/api/stream/start") {
      starts++;
      if (starts === 1) return { ok: false, status: 409, json: async () => ({ error: "window_not_found" }) };
      available = true;
    }
    return { ok: true, status: 200, json: async () => ({}) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(container.textContent).toContain("remote.waitingForWindow");
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/games/launch")).toHaveLength(1);
    expect(mocks.connect).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(starts).toBe(2);
    expect(mocks.connect).toHaveBeenCalledOnce();
    expect(container.querySelector<HTMLVideoElement>("video")?.srcObject).toBeInstanceOf(FakeMediaStream);
    expect(container.querySelector("video")?.nextElementSibling).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([false, true])(
  "retries a failed capture start after launch and reports persistent errors: %s",
  async (persistent) => {
    vi.useFakeTimers();
    let starts = 0;
    const fetchMock = vi.fn(async (path: string) => {
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test", running: false }],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/stream/start") {
        starts++;
        if (persistent || starts === 1)
          return { ok: false, status: 409, json: async () => ({ error: "stream_start_failed" }) };
      }
      return { ok: true, status: 200, json: async () => ({}) };
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("MediaStream", FakeMediaStream);
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => gameCover(container).click());
      await act(async () => {
        await vi.advanceTimersByTimeAsync(persistent ? 3000 : 1000);
      });
      expect(fetchMock.mock.calls.filter(([path]) => path === "/api/games/launch")).toHaveLength(1);
      expect(starts).toBe(persistent ? 4 : 2);
      if (persistent) {
        expect(container.textContent).toContain("remote.gameErrors.stream_start_failed");
        expect(mocks.connect).not.toHaveBeenCalled();
      } else {
        expect(mocks.connect).toHaveBeenCalledOnce();
      }
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("does not retry a failed capture start when connecting to an already-running game", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/stream/start")
      return { ok: false, status: 409, json: async () => ({ error: "stream_start_failed" }) };
    return successResponse(false);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(container.textContent).toContain("remote.gameErrors.stream_start_failed");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the library first, opens the stream on launch, and returns after a normal end", async () => {
  vi.useFakeTimers();
  let streaming = false;
  let ended = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(streaming, ended ? "window_closed" : null);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: false }],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/games/thumbnail")
        return {
          ok: true,
          status: 200,
          json: async () => ({ image: { data: "data:image/jpeg;base64,YQ==", source: "fanza", wide: false } }),
        };
      if (path === "/api/stream/start") streaming = true;
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    const library = container.querySelector(".remote-games")!.parentElement!;
    expect(library.hidden).toBe(false);
    expect(container.querySelector(".remote-game-cover img")?.getAttribute("src")).toBe("data:image/jpeg;base64,YQ==");
    await act(async () => (container.querySelector(".remote-game-cover") as HTMLButtonElement).click());
    expect(library.hidden).toBe(true);
    expect(container.querySelector(".remote-display")?.hasAttribute("hidden")).toBe(false);
    expect(mocks.connect).toHaveBeenCalledOnce();
    streaming = false;
    ended = true;
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    expect(library.hidden).toBe(false);
    expect(container.textContent).toContain("remote.windowClosed");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("uses the desktop thumbnail display rules for each source and orientation", async () => {
  const thumbnails = [
    { source: "fanza", wide: false, display: "cover" },
    { source: "exe", wide: true, display: "icon" },
    { source: "steam", wide: true, display: "wide" },
    { source: "dlsite", wide: false, display: "portrait" },
    { source: null, wide: false, display: "portrait" },
  ];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, options: RequestInit) => {
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: thumbnails.map((_, index) => ({ gameId: String(index), title: "Test", running: false })),
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/games/thumbnail") {
        const { gameId } = JSON.parse(String(options.body));
        const { source, wide } = thumbnails[Number(gameId)];
        return {
          ok: true,
          status: 200,
          json: async () => ({ image: { data: "data:image/jpeg;base64,YQ==", source, wide } }),
        };
      }
      return successResponse(false);
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    const images = container.querySelectorAll(".remote-game-cover img");
    expect(images).toHaveLength(thumbnails.length);
    thumbnails.forEach((thumbnail, index) => {
      expect(images[index].className).toBe(`remote-thumbnail-${thumbnail.display}`);
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows stored covers at once and loads only the changed ones", async () => {
  const cover = (data: string, version: string) => ({
    data: `data:image/jpeg;base64,${data}`,
    source: "fanza",
    wide: false,
    version,
  });
  mocks.thumbnails.set("same", cover("c2FtZQ==", "v1"));
  mocks.thumbnails.set("changed", cover("b2xk", "v1"));
  mocks.thumbnails.set("lost", cover("bG9zdA==", "v1"));
  mocks.thumbnails.set("removed", cover("Z29uZQ==", "v1"));
  const answers: Record<string, object> = {
    same: { unchanged: true },
    changed: { image: cover("bmV3", "v2") },
    lost: { image: null },
    added: { image: cover("YWRk", "v1") },
  };
  let answer!: () => void;
  const answered = new Promise<void>((resolve) => {
    answer = resolve;
  });
  const requests: object[] = [];
  let paired = true;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, options: RequestInit) => {
      if (!paired) return { ok: false, status: 401, json: async () => ({}) };
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: Object.keys(answers).map((gameId) => ({ gameId, title: gameId, running: false })),
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/games/thumbnail") {
        const body = JSON.parse(String(options.body));
        requests.push(body);
        await answered;
        return { ok: true, status: 200, json: async () => answers[body.gameId] };
      }
      return successResponse(false);
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const shown = () =>
    [...container.querySelectorAll(".remote-game-cover img")].map((image) => image.getAttribute("src")).sort();
  const sources = (...data: string[]) => data.map((value) => `data:image/jpeg;base64,${value}`).sort();
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(shown()).toEqual(sources("c2FtZQ==", "b2xk", "bG9zdA=="));
    await act(async () => answer());
    expect(shown()).toEqual(sources("c2FtZQ==", "bmV3", "YWRk"));
    expect(requests).toHaveLength(4);
    expect(requests).toEqual(
      expect.arrayContaining([
        { gameId: "same", version: "v1" },
        { gameId: "changed", version: "v1" },
        { gameId: "lost", version: "v1" },
        { gameId: "added" },
      ]),
    );
    expect([...mocks.thumbnails.keys()].sort()).toEqual(["added", "changed", "same"]);
    expect(mocks.thumbnails.get("changed")).toEqual(cover("bmV3", "v2"));
    // A device that is no longer paired keeps none of them.
    paired = false;
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(mocks.thumbnails.size).toBe(0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    mocks.thumbnails.clear();
  }
});

it("continues loading covers when the game list refreshes", async () => {
  vi.useFakeTimers();
  let finishThumbnail!: (response: ReturnType<typeof successResponse>) => void;
  const firstThumbnail = new Promise<ReturnType<typeof successResponse>>((resolve) => {
    finishThumbnail = resolve;
  });
  let thumbnailRequests = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [
              { gameId: "game-1", title: "First", running: false },
              { gameId: "game-2", title: "Second", running: false },
            ],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/games/thumbnail" && ++thumbnailRequests === 1) return firstThumbnail;
      return successResponse(false);
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(thumbnailRequests).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    await act(async () => {
      finishThumbnail(successResponse(false));
    });
    expect(thumbnailRequests).toBe(2);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("opens remote settings over the stream and keeps input settings on this device", async () => {
  localStorage.setItem("primula.remote.settings", JSON.stringify({ reverseSwipe: true, mouseHover: "invalid" }));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const option = (key: string) =>
    [...container.querySelectorAll("label")]
      .find((label) => label.textContent === key)!
      .querySelector<HTMLInputElement>("input")!;
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => button(container, "remote.settings").click());
    const settings = container.querySelector<HTMLElement>(".remote-settings")!;
    expect(settings.hidden).toBe(false);
    expect(button(container, "remote.backToGames").closest("[hidden]")).not.toBeNull();
    expect(container.querySelector(".remote-display")?.hasAttribute("hidden")).toBe(true);
    expect(option("remote.reverseSwipe").checked).toBe(true);
    expect(option("remote.mouseHover").checked).toBe(true);
    await act(async () => option("remote.reverseWheel").click());
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!)).toEqual({
      blackBarClick: true,
      blackBarTarget: "center",
      blackBarPoints: {},
      mouseHover: true,
      reverseWheel: true,
      reverseSwipe: true,
      fixedWheelScroll: false,
      hideUnavailableButtons: false,
      autoEnableAudio: false,
      mixAudio: false,
      streamVolume: 100,
      autoDisplay: "none",
      threeFingerDisplay: "none",
      middleHoldDisplay: "none",
      showClock: true,
      expandedInfo: "none",
      normalInfo: "none",
      infoPlaytime: "none",
      infoSize: 100,
      streamQuality: "standard",
      language: "system",
      theme: "system",
    });
    await act(async () => button(container, "remote.closeSettings").click());
    expect(settings.hidden).toBe(true);
    expect(button(container, "remote.backToGames").closest("[hidden]")).toBeNull();
    expect(container.querySelector(".remote-display")?.hasAttribute("hidden")).toBe(false);
    expect(close).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("scrolls every remote page by a fixed distance for each wheel event only when the setting is on", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  let now = 0;
  let frame: FrameRequestCallback | null = null;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frame = callback;
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {
    frame = null;
  });
  let scrollY = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => scrollY);
  vi.spyOn(document.documentElement, "scrollHeight", "get").mockReturnValue(window.innerHeight + 250);
  const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(((_x: number, y: number) => {
    scrollY = y;
  }) as typeof window.scrollTo);
  const runFrame = () => {
    const callback = frame!;
    frame = null;
    now += 16;
    callback(now);
  };
  const settle = () => {
    while (frame) runFrame();
  };
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const wheel = (init: WheelEventInit, target = ".remote-games") => {
    const event = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init });
    container.querySelector(target)!.dispatchEvent(event);
    return event.defaultPrevented;
  };
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(wheel({ deltaY: 4 })).toBe(false);
    await act(async () => button(container, "remote.settings").click());
    await act(async () =>
      [...container.querySelectorAll("label")]
        .find((label) => label.textContent === "remote.fixedWheelScroll")!
        .querySelector("input")!
        .click(),
    );
    expect(wheel({ deltaY: 4 }, ".remote-settings")).toBe(true);
    // The page moves there over several frames instead of jumping.
    runFrame();
    expect(scrollY).toBeGreaterThan(0);
    expect(scrollY).toBeLessThan(50);
    settle();
    expect(scrollY).toBe(150);
    await act(async () => button(container, "remote.closeSettings").click());
    expect(wheel({ deltaY: 4 })).toBe(true);
    runFrame();
    // Steps add up while the page is still moving, up to its end.
    expect(wheel({ deltaY: 250 })).toBe(true);
    settle();
    expect(scrollY).toBe(250);
    expect(wheel({ deltaY: -4 })).toBe(true);
    settle();
    expect(scrollY).toBe(100);
    expect(wheel({ deltaX: 10, deltaY: 1 })).toBe(false);
    expect(wheel({ deltaY: 4, ctrlKey: true })).toBe(false);
    expect(frame).toBeNull();
    // A touch stops the movement where it is.
    wheel({ deltaY: -4 });
    runFrame();
    const stopped = scrollY;
    window.dispatchEvent(new Event("pointerdown"));
    settle();
    expect(scrollY).toBe(stopped);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    scrollTo.mockRestore();
  }
});

it("resets every remote setting to its default after confirmation", async () => {
  const saved = {
    blackBarClick: false,
    blackBarTarget: "nearest",
    blackBarPoints: { "game-1": { x: 0.2, y: 0.9, title: "Game" } },
    mouseHover: false,
    reverseWheel: true,
    reverseSwipe: true,
    fixedWheelScroll: true,
    hideUnavailableButtons: true,
    autoEnableAudio: true,
    mixAudio: true,
    streamVolume: 250,
    autoDisplay: "expanded",
    threeFingerDisplay: "expanded",
    middleHoldDisplay: "expanded",
    showClock: false,
    expandedInfo: "overlay",
    normalInfo: "outside",
    infoPlaytime: "total",
    infoSize: 150,
    streamQuality: "saver",
    // The language this browser already has, so that resetting does not reload the page.
    language: "en",
    theme: "light",
  };
  localStorage.setItem("primula.remote.settings", JSON.stringify(saved));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const stored = () => JSON.parse(localStorage.getItem("primula.remote.settings")!);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    const reset = button(container, "remote.resetSettings");
    expect(reset.disabled).toBe(false);
    await act(async () => reset.click());
    expect(container.querySelector("dialog")?.textContent).toContain("remote.resetSettingsConfirmation");
    await act(async () => button(container, "remote.cancelResetSettings").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(stored()).toEqual(saved);
    await act(async () => reset.click());
    await act(async () => button(container, "remote.resetSettingsAction").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(stored()).toEqual({
      blackBarClick: true,
      blackBarTarget: "center",
      blackBarPoints: {},
      mouseHover: true,
      reverseWheel: false,
      reverseSwipe: false,
      fixedWheelScroll: false,
      hideUnavailableButtons: false,
      autoEnableAudio: false,
      mixAudio: false,
      streamVolume: 100,
      autoDisplay: "none",
      threeFingerDisplay: "none",
      middleHoldDisplay: "none",
      showClock: true,
      expandedInfo: "none",
      normalInfo: "none",
      infoPlaytime: "none",
      infoSize: 100,
      streamQuality: "standard",
      language: "system",
      theme: "system",
    });
    expect(container.querySelector<HTMLInputElement>('input[name="remote-three-finger-display"]:checked')?.value).toBe(
      "none",
    );
    expect(reset.disabled).toBe(true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("saves the language chosen on this device and reloads the page only when the shown language changes", async () => {
  vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-FR", "ja-JP", "en-US"]);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  const stored = () => JSON.parse(localStorage.getItem("primula.remote.settings")!).language;
  const reload = vi.fn(() => stored());
  vi.stubGlobal("location", { reload });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const choice = (language: string) =>
    container.querySelector<HTMLInputElement>(`input[name="remote-language"][value="${language}"]`)!;
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(choice("system").checked).toBe(true);
    await act(async () => choice("ja").click());
    expect(stored()).toBe("ja");
    expect(reload).not.toHaveBeenCalled();
    await act(async () => choice("en").click());
    expect(reload).toHaveBeenCalledTimes(1);
    // The choice is saved before the page goes away.
    expect(reload).toHaveReturnedWith("en");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the colors chosen on this device and follows the browser's setting by default", async () => {
  let prefersLight = true;
  const listeners = new Set<() => void>();
  vi.stubGlobal("matchMedia", () => ({
    get matches() {
      return prefersLight;
    },
    addEventListener: (_type: string, listener: () => void) => listeners.add(listener),
    removeEventListener: (_type: string, listener: () => void) => listeners.delete(listener),
  }));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const choice = (theme: string) =>
    container.querySelector<HTMLInputElement>(`input[name="remote-theme"][value="${theme}"]`)!;
  const shown = () => document.documentElement.dataset.theme;
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(choice("system").checked).toBe(true);
    expect(shown()).toBe("light");
    prefersLight = false;
    await act(async () => listeners.forEach((listener) => listener()));
    expect(shown()).toBe("dark");
    await act(async () => choice("light").click());
    expect(shown()).toBe("light");
    expect(listeners.size).toBe(0);
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).theme).toBe("light");
    await act(async () => choice("dark").click());
    expect(shown()).toBe("dark");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    delete document.documentElement.dataset.theme;
  }
});

it.each([
  ["system", ["fr-FR", "ja-JP", "en-US"], "ja"],
  ["system", ["fr-FR"], "en"],
  ["en", ["ja-JP"], "en"],
  ["ja", ["en-US"], "ja"],
  ["invalid", ["ja-JP"], "ja"],
])("shows the saved language %s in a browser set to %s as %s", (language, languages, shown) => {
  vi.spyOn(navigator, "languages", "get").mockReturnValue(languages);
  localStorage.setItem("primula.remote.settings", JSON.stringify({ language }));
  expect(resolveLanguage(loadSettings().language)).toBe(shown);
});

it.each([
  ["expanded", false, false],
  ["fullscreen", true, false],
  ["fullscreen", true, true],
] as const)(
  "opens the stream with the saved %s display (fullscreen accepted: %s, rejected: %s)",
  async (mode, supported, rejected) => {
    localStorage.setItem("primula.remote.settings", JSON.stringify({ autoDisplay: mode }));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_path: string) => successResponse(true)),
    );
    vi.stubGlobal("MediaStream", FakeMediaStream);
    mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
    let fullscreen: Element | null = null;
    const requestFullscreen = vi.fn(async function (this: Element) {
      if (rejected) throw new Error("not allowed");
      // eslint-disable-next-line @typescript-eslint/no-this-alias -- the element asked to fill the screen
      fullscreen = this;
    });
    if (supported) {
      Object.defineProperty(document, "fullscreenEnabled", { configurable: true, value: true });
      Object.defineProperty(document, "fullscreenElement", { configurable: true, get: () => fullscreen });
      Object.defineProperty(HTMLElement.prototype, "requestFullscreen", {
        configurable: true,
        value: requestFullscreen,
      });
    }
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      const display = container.querySelector(".remote-display")!;
      expect(requestFullscreen).toHaveBeenCalledTimes(mode === "fullscreen" ? 1 : 0);
      expect(fullscreen).toBe(mode === "fullscreen" && !rejected ? display : null);
      expect(display.classList.contains("expanded")).toBe(mode === "expanded" || rejected);
      expect(container.querySelector('[role="alert"]')).toBeNull();
      // Only Primula's window has a window to fill the screen with.
      expect(mocks.requestWindowFullscreen).not.toHaveBeenCalled();
    } finally {
      await act(async () => root.unmount());
      delete (document as { fullscreenEnabled?: boolean }).fullscreenEnabled;
      delete (document as { fullscreenElement?: Element | null }).fullscreenElement;
      delete (HTMLElement.prototype as { requestFullscreen?: unknown }).requestFullscreen;
      container.remove();
    }
  },
);

it("fills the screen with Primula's window when the page that it opened cannot go fullscreen itself", async () => {
  vi.useFakeTimers();
  localStorage.setItem("primula.remote.settings", JSON.stringify({ autoDisplay: "fullscreen" }));
  let available = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/games/status")
        return {
          ok: true,
          status: 200,
          json: async () => ({ runningGameIds: [], uncertainGameIds: [], incomplete: false, streamGameId: null }),
        };
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/stream/start") available = true;
      return successResponse(available);
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.defineProperty(document, "fullscreenEnabled", { configurable: true, value: true });
  Object.defineProperty(HTMLElement.prototype, "requestFullscreen", {
    configurable: true,
    value: vi.fn().mockRejectedValue(new Error("not allowed")),
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp launch={{ ticket: "ticket-1", name: "PC", gameId: "game-1" }} />));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    const display = container.querySelector(".remote-display")!;
    expect(display.classList.contains("expanded")).toBe(true);
    expect(mocks.requestWindowFullscreen.mock.calls).toEqual([[true]]);
    await act(async () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(display.classList.contains("expanded")).toBe(false);
    expect(mocks.requestWindowFullscreen.mock.calls).toEqual([[true], [false]]);
  } finally {
    await act(async () => root.unmount());
    delete (document as { fullscreenEnabled?: boolean }).fullscreenEnabled;
    delete (HTMLElement.prototype as { requestFullscreen?: unknown }).requestFullscreen;
    container.remove();
  }
});

it("disables the fullscreen option on iOS and falls back to the expanded view", async () => {
  localStorage.setItem("primula.remote.settings", JSON.stringify({ autoDisplay: "fullscreen" }));
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
  Object.defineProperty(document, "fullscreenEnabled", { configurable: true, value: true });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const radio = (mode: string) =>
    container.querySelector<HTMLInputElement>(`input[name="remote-auto-display"][value="${mode}"]`)!;
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    expect(radio("fullscreen").disabled).toBe(true);
    expect(radio("expanded").checked).toBe(true);
    expect(container.textContent).toContain("remote.fullscreenNotSupported");
    await act(async () => radio("none").click());
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).autoDisplay).toBe("none");
  } finally {
    await act(async () => root.unmount());
    delete (document as { fullscreenEnabled?: boolean }).fullscreenEnabled;
    container.remove();
  }
});

it("hides the fullscreen and picture-in-picture buttons this browser cannot use only when the setting is on", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
  Object.defineProperty(navigator, "standalone", { configurable: true, value: true });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const has = (key: string) =>
    [...container.querySelectorAll("button")].some(
      (item) => item.textContent === key || item.getAttribute("aria-label") === key,
    );
  const option = () =>
    [...container.querySelectorAll("label")]
      .find((label) => label.textContent === "remote.hideUnavailableButtons")!
      .querySelector<HTMLInputElement>("input")!;
  const translate = mocks.t;
  mocks.t = (key: string, options?: { targets?: string }) => (options?.targets ? `${key}:${options.targets}` : key);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    // iOS has no fullscreen, and Home Screen web apps cannot use picture-in-picture, but the buttons explain that.
    expect(has("remote.fullscreen")).toBe(true);
    expect(has("remote.pictureInPicture")).toBe(true);
    expect(button(container, "remote.fullscreen").getAttribute("aria-disabled")).toBe("true");
    expect(button(container, "remote.pictureInPicture").getAttribute("aria-disabled")).toBe("true");
    await act(async () => button(container, "remote.settings").click());
    expect(option().checked).toBe(false);
    expect(container.querySelector("#remote-hide-unavailable-buttons-targets")?.textContent).toBe(
      "remote.hideUnavailableButtonsTargets:remote.unavailableFeatures.fullscreenremote.listSeparatorremote.unavailableFeatures.pictureInPicture",
    );
    await act(async () => option().click());
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).hideUnavailableButtons).toBe(true);
    expect(has("remote.fullscreen")).toBe(false);
    expect(has("remote.pictureInPicture")).toBe(false);
    expect(has("remote.expand")).toBe(true);
  } finally {
    await act(async () => root.unmount());
    mocks.t = translate;
    Reflect.deleteProperty(navigator, "standalone");
    container.remove();
  }
});

it("connects when opening an existing stream and reconnects after returning to the library", async () => {
  const fetchMock = vi.fn(async (_path: string) => successResponse(true));
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(mocks.connect).not.toHaveBeenCalled();
    expect(button(container, "remote.openStream").closest(".remote-header-actions")?.firstElementChild).toBe(
      button(container, "remote.openStream"),
    );
    expect(container.querySelector(".remote-games")?.contains(button(container, "remote.openStream"))).toBe(false);
    await act(async () => button(container, "remote.openStream").click());
    expect(mocks.connect).toHaveBeenCalledOnce();
    expect(container.querySelector('[aria-label="remote.openStream"]')).toBeNull();
    expect(button(container, "remote.backToGames").closest("[hidden]")).toBeNull();
    expect(container.querySelector<HTMLVideoElement>("video")?.srcObject).toBeInstanceOf(FakeMediaStream);
    await act(async () => button(container, "remote.backToGames").click());
    expect(close).toHaveBeenCalledOnce();
    await act(async () => button(container, "remote.openStream").click());
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/games/launch" || path === "/api/stream/start")).toBe(
      false,
    );
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps a window that Primula opened on the stream when the page is loaded again", async () => {
  // Loading the page again does not start the stream, so the display chosen for a stream start is not applied.
  localStorage.setItem("primula.remote.settings", JSON.stringify({ autoDisplay: "expanded" }));
  sessionStorage.setItem("primula-remote-stream-only", "1");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(mocks.connect).toHaveBeenCalledOnce();
    expect(container.querySelector('[aria-label="remote.backToGames"]')).toBeNull();
    expect(container.querySelector(".remote-games-header")).toBeNull();
    expect(container.querySelector(".remote-display")!.classList.contains("expanded")).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reconnects after rechecking an available stream", async () => {
  vi.useFakeTimers();
  let streaming = true;
  let release: (() => void) | null = null;
  let holdSession = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => {
      if (!holdSession) return successResponse(streaming);
      return new Promise((resolve) => {
        release = () => resolve(successResponse(streaming));
      });
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    expect(mocks.connect).toHaveBeenCalledOnce();
    holdSession = true;
    await act(async () => button(container, "remote.reconnect").click());
    expect(container.textContent).not.toContain("remote.checking");
    expect(button(container, "remote.reconnect").disabled).toBe(true);
    holdSession = false;
    await act(async () => release!());
    expect(close).toHaveBeenCalledOnce();
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    streaming = false;
    await act(async () => button(container, "remote.reconnect").click());
    expect(close).toHaveBeenCalledTimes(2);
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    streaming = true;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3500);
    });
    expect(button(container, "remote.connect")).toBeDefined();
    expect(mocks.connect).toHaveBeenCalledTimes(2);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reconnects a dropped stream after returning to the page", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  let hidden = false;
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  const setHidden = async (value: boolean) => {
    hidden = value;
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
  };
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    expect(mocks.connect).toHaveBeenCalledOnce();

    await setHidden(true);
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    await setHidden(false);
    expect(mocks.connect).toHaveBeenCalledTimes(2);

    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    await setHidden(true);
    await setHidden(false);
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    await act(async () => {
      callbacks.onConnectionState("disconnected");
    });
    expect(mocks.connect).toHaveBeenCalledTimes(3);

    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    await act(async () => button(container, "remote.disconnect").click());
    await setHidden(true);
    await setHidden(false);
    expect(mocks.connect).toHaveBeenCalledTimes(3);
  } finally {
    await act(async () => root.unmount());
    delete (document as { hidden?: unknown }).hidden;
    container.remove();
  }
});

it("replaces a dropped connection that does not recover, and gives up on one that never connects", async () => {
  vi.useFakeTimers();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const close = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(mocks.connect).toHaveBeenCalledOnce();

    // A drop that recovers in time keeps the connection.
    await act(async () => callbacks.onConnectionState("disconnected"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    await act(async () => callbacks.onConnectionState("connected"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(mocks.connect).toHaveBeenCalledOnce();

    await act(async () => callbacks.onConnectionState("disconnected"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(close).toHaveBeenCalledOnce();
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    expect(container.textContent).not.toContain("remote.connectionStalled");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(close).toHaveBeenCalledTimes(2);
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("remote.connectionStalled");
    expect(button(container, "remote.connect")).toBeDefined();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["stopped", { streamAvailable: false, streamEndReason: "stopped", switchedStreamIds: [] }, "remote.streamStopped"],
  [
    "switched",
    { streamAvailable: true, streamEndReason: null, switchedStreamIds: ["stream-1"] },
    "remote.streamSwitched",
  ],
] as const)(
  "returns to the library instead of reconnecting when the stream was %s while away",
  async (_, status, notice) => {
    let session: object = { streamAvailable: true, streamEndReason: null, switchedStreamIds: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => ({
        ok: true,
        status: 200,
        json: async () => ({ ...unlocked, ...session, games: [], more: false, streamGameId: null }),
      })),
    );
    vi.stubGlobal("MediaStream", FakeMediaStream);
    let callbacks!: RemoteConnectionEvents;
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput: vi.fn(), close: vi.fn() };
    });
    let hidden = false;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    const setHidden = async (value: boolean) => {
      hidden = value;
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
    };
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      await act(async () => {
        callbacks.onStreamIdentity("stream-1");
        callbacks.onConnectionState("connected");
      });
      await setHidden(true);
      session = status;
      await act(async () => {
        callbacks.onConnectionState("closed");
      });
      await setHidden(false);
      expect(mocks.connect).toHaveBeenCalledOnce();
      expect(container.querySelector<HTMLElement>(".remote-games")!.parentElement!.hidden).toBe(false);
      expect(container.textContent).toContain(notice);
    } finally {
      await act(async () => root.unmount());
      delete (document as { hidden?: unknown }).hidden;
      container.remove();
    }
  },
);

it.each([
  ["muted", true],
  ["enabled", false],
] as const)("keeps %s audio when reconnecting after returning to the page", async (choice, muted) => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  let hidden = false;
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  const setHidden = async (value: boolean) => {
    hidden = value;
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
  };
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    await act(async () =>
      button(container, choice === "muted" ? "remote.continueMuted" : "remote.enableAudio").click(),
    );
    await setHidden(true);
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    await setHidden(false);
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector("video")?.muted).toBe(muted);
    expect(container.querySelector("dialog")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    delete (document as { hidden?: unknown }).hidden;
    container.remove();
  }
});

it("keeps the screen awake only while connected and requests it again after returning", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const locks: { released: boolean; release: ReturnType<typeof vi.fn> }[] = [];
  const request = vi.fn(async () => {
    const lock = {
      released: false,
      release: vi.fn(async () => {
        lock.released = true;
      }),
    };
    locks.push(lock);
    return lock;
  });
  Object.defineProperty(navigator, "wakeLock", { configurable: true, value: { request } });
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  let hidden = false;
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    expect(request).not.toHaveBeenCalled();
    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    expect(request).toHaveBeenCalledExactlyOnceWith("screen");

    hidden = true;
    locks[0].released = true;
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    hidden = false;
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(request).toHaveBeenCalledTimes(2);

    await act(async () => button(container, "remote.disconnect").click());
    expect(locks[1].release).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    delete (navigator as { wakeLock?: unknown }).wakeLock;
    delete (document as { hidden?: unknown }).hidden;
    container.remove();
  }
});

it("keeps the stream screen visible when streaming fails", async () => {
  vi.useFakeTimers();
  let failed = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return failed ? successResponse(false, "failed") : successResponse(true);
      return successResponse();
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    failed = true;
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(true);
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remote.connectionError");
    expect(button(container, "remote.backToGames").closest("[hidden]")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["game", "muted"],
  ["game", "audio"],
  ["button", "muted"],
  ["button", "audio"],
] as const)("asks for audio again after %s reconnect when the previous choice was %s", async (entry, choice) => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "active" }) };
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: "game-1",
          }),
        };
      return successResponse(true);
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    const video = container.querySelector("video")!;
    expect(video.muted).toBe(true);
    await act(async () => {
      callbacks.onTrack({ kind: "video" } as MediaStreamTrack);
    });
    expect(container.querySelector("dialog")).toBeNull();
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(video.muted).toBe(true);
    expect(container.querySelector("dialog[open]")?.textContent).toContain("remote.audioPrompt");
    expect(document.activeElement).toBe(button(container, "remote.enableAudio"));
    await act(async () =>
      button(container, choice === "muted" ? "remote.continueMuted" : "remote.enableAudio").click(),
    );
    expect(video.muted).toBe(choice === "muted");

    await act(async () => button(container, "remote.backToGames").click());
    await act(async () => {
      (entry === "game" ? gameCover(container) : button(container, "remote.openStream")).click();
    });
    expect(video.muted).toBe(true);
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(video.muted).toBe(true);
    expect(container.querySelector("dialog[open]")?.textContent).toContain("remote.audioPrompt");
    await act(async () => button(container, "remote.enableAudio").click());
    expect(video.muted).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("plays video muted and enables audio on request", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: null,
          }),
        };
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    const video = container.querySelector("video")!;
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(play).toHaveBeenCalledOnce();
    expect(video.muted).toBe(true);
    expect(button(container, "remote.unmute").disabled).toBe(false);
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector("dialog[open]")?.textContent).toContain("remote.audioPrompt");
    await act(async () => button(container, "remote.enableAudio").click());
    expect(video.muted).toBe(false);
    expect(play).toHaveBeenCalledTimes(2);
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector("dialog")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([false, true])(
  "plays the audio at once when this browser is set to, and offers it if the browser blocks it (blocked: %s)",
  async (blocked) => {
    localStorage.setItem("primula.remote.settings", JSON.stringify({ autoEnableAudio: true }));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_path: string) => successResponse(true)),
    );
    vi.stubGlobal("MediaStream", FakeMediaStream);
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (
      this: HTMLMediaElement,
    ) {
      if (blocked && !this.muted) throw new DOMException("blocked", "NotAllowedError");
    });
    vi.spyOn(console, "error").mockImplementation(() => {});
    let callbacks!: RemoteConnectionEvents;
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput: vi.fn(), close: vi.fn() };
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      const video = container.querySelector("video")!;
      await act(async () => {
        callbacks.onConnectionState("connected");
        callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
      });
      expect(play).toHaveBeenCalledTimes(blocked ? 2 : 1);
      expect(video.muted).toBe(blocked);
      // A blocked attempt is not an error: the audio is offered as without the setting.
      expect(container.querySelector('[role="alert"]')).toBeNull();
      expect(Boolean(container.querySelector("dialog[open]")?.textContent?.includes("remote.audioPrompt"))).toBe(
        blocked,
      );
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("leaves the audio to the user on iOS, whatever the setting", async () => {
  localStorage.setItem("primula.remote.settings", JSON.stringify({ autoEnableAudio: true }));
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(true)),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector("video")!.muted).toBe(true);
    const audioSwitch = Array.from(container.querySelectorAll<HTMLInputElement>('input[role="switch"]')).find(
      (input) => input.closest("label")?.textContent === "remote.autoEnableAudio",
    )!;
    expect(audioSwitch.disabled).toBe(true);
    expect(audioSwitch.checked).toBe(false);
    expect(container.textContent).toContain("remote.autoEnableAudioNotSupported");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("plays the audio along with other apps while the setting is on, where the browser allows it", async () => {
  const audioSession = { type: "auto" };
  Object.defineProperty(navigator, "audioSession", { value: audioSession, configurable: true });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    const mixSwitch = Array.from(container.querySelectorAll<HTMLInputElement>('input[role="switch"]')).find(
      (input) => input.closest("label")?.textContent === "remote.mixAudio",
    )!;
    expect(mixSwitch.disabled).toBe(false);
    expect(mixSwitch.checked).toBe(false);
    expect(audioSession.type).toBe("auto");
    await act(async () => mixSwitch.click());
    expect(audioSession.type).toBe("ambient");
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).mixAudio).toBe(true);
    await act(async () => mixSwitch.click());
    expect(audioSession.type).toBe("auto");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    delete (navigator as Navigator & { audioSession?: unknown }).audioSession;
  }
});

it("offers no audio mixing where the browser lacks it", async () => {
  localStorage.setItem("primula.remote.settings", JSON.stringify({ mixAudio: true }));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_path: string) => successResponse(false)),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    const mixSwitch = Array.from(container.querySelectorAll<HTMLInputElement>('input[role="switch"]')).find(
      (input) => input.closest("label")?.textContent === "remote.mixAudio",
    )!;
    expect(mixSwitch.disabled).toBe(true);
    expect(mixSwitch.checked).toBe(false);
    expect(container.textContent).toContain("remote.mixAudioNotSupported");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("resumes the stream paused from the picture-in-picture window when it closes", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: null,
          }),
        };
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    const video = container.querySelector("video")!;
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onTrack({ kind: "video" } as MediaStreamTrack);
    });
    expect(play).toHaveBeenCalledOnce();
    let paused = false;
    Object.defineProperty(video, "paused", { configurable: true, get: () => paused });
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(play).toHaveBeenCalledOnce();
    paused = true;
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(play).toHaveBeenCalledTimes(2);
    Object.assign(video, { webkitPresentationMode: "inline" });
    await act(async () => video.dispatchEvent(new Event("webkitpresentationmodechanged")));
    expect(play).toHaveBeenCalledTimes(3);
    // Closing the window leaves the page in the background, where the stream waits until the page is shown.
    let hidden = true;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(pause).toHaveBeenCalledOnce();
    expect(play).toHaveBeenCalledTimes(3);
    hidden = false;
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(play).toHaveBeenCalledTimes(4);
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(play).toHaveBeenCalledTimes(4);
    // Safari on iOS can report the page as visible behind the Home Screen, so a page without focus also waits, and a
    // playback the system resumes meanwhile is paused again.
    let focused = false;
    const hasFocus = vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(pause).toHaveBeenCalledTimes(2);
    expect(play).toHaveBeenCalledTimes(4);
    await act(async () => video.dispatchEvent(new Event("play")));
    expect(pause).toHaveBeenCalledTimes(3);
    // Showing the page resumes it even before the focus returns.
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(play).toHaveBeenCalledTimes(5);
    await act(async () => video.dispatchEvent(new Event("play")));
    expect(pause).toHaveBeenCalledTimes(3);
    // Focus that returns without an event is found by checking again while waiting.
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
      expect(pause).toHaveBeenCalledTimes(4);
      await act(async () => vi.advanceTimersByTime(1000));
      expect(play).toHaveBeenCalledTimes(5);
      focused = true;
      await act(async () => vi.advanceTimersByTime(1000));
      expect(play).toHaveBeenCalledTimes(6);
      await act(async () => vi.advanceTimersByTime(1000));
      expect(play).toHaveBeenCalledTimes(6);
    } finally {
      vi.useRealTimers();
    }
    hasFocus.mockRestore();
  } finally {
    Reflect.deleteProperty(document, "hidden");
    await act(async () => root.unmount());
    container.remove();
  }
});

it("offers the audio again when the stream resumes from picture-in-picture in the background or the browser blocks it", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: null,
          }),
        };
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    const video = container.querySelector("video")!;
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onTrack({ kind: "video" } as MediaStreamTrack);
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    await act(async () => button(container, "remote.enableAudio").click());
    expect(video.muted).toBe(false);
    expect(container.querySelector("dialog[open]")).toBeNull();
    Object.defineProperty(video, "paused", { configurable: true, get: () => true });
    play.mockRejectedValueOnce(new DOMException("Playback blocked", "NotAllowedError"));
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(video.muted).toBe(true);
    expect(container.querySelector("dialog[open]")?.textContent).toContain("remote.audioPrompt");
    expect(container.querySelector('[role="alert"]')).toBeNull();
    await act(async () => button(container, "remote.enableAudio").click());
    expect(video.muted).toBe(false);
    expect(container.querySelector("dialog[open]")).toBeNull();
    // Closing the window behind the Home Screen resumes the stream muted and offers the audio once the page is shown.
    let hidden = true;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(video.muted).toBe(false);
    hidden = false;
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(video.muted).toBe(true);
    expect(container.querySelector("dialog[open]")?.textContent).toContain("remote.audioPrompt");
    expect(container.querySelector('[role="alert"]')).toBeNull();
    await act(async () => button(container, "remote.enableAudio").click());
    expect(video.muted).toBe(false);
    // Closing it in front keeps the audio.
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(video.muted).toBe(false);
    expect(container.querySelector("dialog[open]")).toBeNull();
    // Desktop browsers give the focus to the picture-in-picture window, so the stream resumes without it.
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    const plays = play.mock.calls.length;
    await act(async () => video.dispatchEvent(new Event("leavepictureinpicture")));
    expect(play).toHaveBeenCalledTimes(plays + 1);
    expect(video.muted).toBe(false);
    expect(container.querySelector("dialog[open]")).toBeNull();
  } finally {
    Reflect.deleteProperty(document, "hidden");
    await act(async () => root.unmount());
    container.remove();
  }
});

it("mutes only local playback, preserves the choice across tracks, and resets it on reconnect", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let rejectAutoPlay!: (reason: DOMException) => void;
  const play = vi
    .spyOn(HTMLMediaElement.prototype, "play")
    .mockImplementationOnce(
      () =>
        new Promise<void>((_, reject) => {
          rejectAutoPlay = reject;
        }),
    )
    .mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(button(container, "remote.mute").disabled).toBe(true);
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onTrack({ kind: "video" } as MediaStreamTrack);
    });
    await act(async () => button(container, "remote.unmute").click());
    await act(async () => button(container, "remote.mute").click());
    await act(async () => {
      rejectAutoPlay(new DOMException("Autoplay blocked", "NotAllowedError"));
    });
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector("video")?.muted).toBe(true);
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.querySelector('[role="alert"]')).toBeNull();
    await act(async () => button(container, "remote.unmute").click());
    expect(container.querySelector("video")?.muted).toBe(false);
    expect(button(container, "remote.mute").disabled).toBe(false);
    expect(play).toHaveBeenCalledTimes(5);
    await act(async () => button(container, "remote.mute").click());
    await act(async () => button(container, "remote.disconnect").click());
    await act(async () => button(container, "remote.connect").click());
    expect(container.querySelector("video")?.muted).toBe(true);
    expect(button(container, "remote.unmute").disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("restores the muted state and reports an error when unmuting is blocked", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "play")
    .mockRejectedValueOnce(new DOMException("Playback blocked", "NotAllowedError"))
    .mockResolvedValue(undefined);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => button(container, "remote.unmute").click());
    expect(container.querySelector("video")?.muted).toBe(true);
    expect(button(container, "remote.unmute").disabled).toBe(false);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.audioBlocked");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps playback muted after declining and offers audio again for a new connection", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    await act(async () => button(container, "remote.continueMuted").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.querySelector("video")?.muted).toBe(true);
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector("dialog")).toBeNull();
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector("dialog[open]")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("waits for the audio track before offering to enable audio", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => button(container, "remote.expand").click());
    await act(async () => {
      callbacks.onTrack({ kind: "video" } as MediaStreamTrack);
    });
    expect(container.querySelector("dialog")).toBeNull();
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    expect(container.querySelector(".remote-display.expanded dialog[open]")).not.toBeNull();
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.querySelector(".remote-display.expanded")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports an audio activation failure without repeatedly prompting", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "play")
    .mockResolvedValueOnce(undefined)
    .mockRejectedValueOnce(new DOMException("Playback blocked", "NotAllowedError"))
    .mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onTrack({ kind: "audio" } as MediaStreamTrack);
    });
    await act(async () => button(container, "remote.enableAudio").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.querySelector("video")?.muted).toBe(true);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.audioBlocked");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("ignores an outdated autoplay rejection after the user enables audio", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let rejectAutoPlay!: (reason: DOMException) => void;
  vi.spyOn(HTMLMediaElement.prototype, "play")
    .mockImplementationOnce(
      () =>
        new Promise<void>((_, reject) => {
          rejectAutoPlay = reject;
        }),
    )
    .mockResolvedValue(undefined);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onTrack({} as MediaStreamTrack);
    });
    await act(async () => button(container, "remote.unmute").click());
    await act(async () => {
      rejectAutoPlay(new DOMException("Autoplay blocked", "NotAllowedError"));
    });
    expect(container.querySelector("video")?.muted).toBe(false);
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  [false, false],
  [true, false],
  [false, true],
])(
  "retries failed playback while preserving audio (expanded: %s, audio enabled: %s)",
  async (expanded, audioEnabled) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
    vi.stubGlobal("MediaStream", FakeMediaStream);
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "play")
      .mockRejectedValueOnce(new Error("Playback failed"))
      .mockResolvedValue(undefined);
    let callbacks!: RemoteConnectionEvents;
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput: vi.fn(), close: vi.fn() };
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.connect").click());
      if (expanded) await act(async () => button(container, "remote.expand").click());
      expect(container.textContent).not.toContain("remote.retryPlayback");
      if (audioEnabled) await act(async () => button(container, "remote.unmute").click());
      else
        await act(async () => {
          callbacks.onTrack({} as MediaStreamTrack);
        });
      expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.playError");
      const retry = expanded
        ? button(container.querySelector<HTMLElement>(".remote-display-error")!, "remote.retryPlayback")
        : button(container, "remote.retryPlayback");
      await act(async () => retry.click());
      expect(container.querySelector("video")?.muted).toBe(!audioEnabled);
      expect(container.querySelector('[role="alert"]')).toBeNull();
      expect(container.textContent).not.toContain("remote.retryPlayback");
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("connects an already running game without launching it again", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: true, status: 200, json: async () => ({}) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/games/launch")).toBe(false);
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("launches after a stale running state while the previous process is still exiting", async () => {
  vi.useFakeTimers();
  let launchRequests = 0;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/games/launch") {
      launchRequests++;
      if (launchRequests > 1) return { ok: true, status: 200, json: async () => ({}) };
    }
    if (path === "/api/stream/start" && launchRequests > 1) {
      return { ok: true, status: 200, json: async () => ({}) };
    }
    return { ok: false, status: 409, json: async () => ({ error: "window_not_found" }) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2200);
    });
    expect(launchRequests).toBe(2);
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(2);
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("retries a launch only while the previous process has no window", async () => {
  vi.useFakeTimers();
  let launchRequests = 0;
  let streamRequests = 0;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: false }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/games/launch") {
      launchRequests++;
      if (launchRequests > 1) return { ok: true, status: 200, json: async () => ({}) };
    }
    if (path === "/api/stream/start") {
      streamRequests++;
      if (streamRequests > 1) return { ok: true, status: 200, json: async () => ({}) };
    }
    return { ok: false, status: 409, json: async () => ({ error: "window_not_found" }) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2200);
    });
    expect(launchRequests).toBe(2);
    expect(streamRequests).toBe(2);
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("stops automatic retries on cancellation and reports an uncertain in-flight request", async () => {
  vi.useFakeTimers();
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: false, status: 409, json: async () => ({ error: "window_not_found" }) };
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => button(container, "remote.cancelLaunch").click());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(container.textContent).toContain("remote.launchCancelled");
    expect(mocks.connect).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("does not retry a stream request with an uncertain result", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: false, status: 504 };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.timeout");
    expect(mocks.connect).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("does not start a stream when the launch result is uncertain", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: false }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: false, status: 504 };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/games/launch")).toHaveLength(1);
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/stream/start")).toBe(false);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.timeout");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("times out a stalled request without retrying an operation that may have completed", async () => {
  vi.useFakeTimers();
  const fetchMock = vi.fn(async (path: string, options?: { signal?: AbortSignal }) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return new Promise<never>((_, reject) => {
      options?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), {
        once: true,
      });
    });
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.timeout");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("requires a known running state before starting the automatic workflow", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: null }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/games/thumbnail") return { ok: true, status: 200, json: async () => ({ image: null }) };
    throw new Error(`Unexpected request: ${path}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.textContent).toContain("remote.gameUnknown");
    expect(gameCover(container).disabled).toBe(true);
    expect(
      fetchMock.mock.calls.filter(([path]) => path === "/api/games/launch" || path === "/api/stream/start"),
    ).toHaveLength(0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("stops waiting after one minute when the game window never appears", async () => {
  vi.useFakeTimers();
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: false, status: 409, json: async () => ({ error: "window_not_found" }) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/start")).toHaveLength(1);
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/games/launch")).toHaveLength(59);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.window_not_found");
    expect(mocks.connect).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("ignores an older session response after starting a stream", async () => {
  vi.useFakeTimers();
  let resolvePoll!: (value: ReturnType<typeof successResponse>) => void;
  const delayedPoll = new Promise<ReturnType<typeof successResponse>>((resolve) => {
    resolvePoll = resolve;
  });
  let sessionRequests = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") {
        sessionRequests++;
        return sessionRequests === 1 ? successResponse(false) : delayedPoll;
      }
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: null,
          }),
        };
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    await act(async () => gameCover(container).click());
    expect(mocks.connect).toHaveBeenCalledOnce();
    await act(async () => {
      resolvePoll(successResponse(false));
    });
    expect(close).not.toHaveBeenCalled();
    expect(container.querySelector("video")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("launches a registered game and starts and stops its stream from the browser", async () => {
  let running = false;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running }],
          more: false,
          streamGameId: null,
        }),
      };
    if (path === "/api/games/launch") running = true;
    return { ok: true, status: 200, json: async () => ({}) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.querySelector(".remote-game-title")?.textContent).toBe("Test game");
    expect(container.querySelector(".remote-game-select")).toBeNull();
    expect(container.textContent).not.toContain("remote.launchGame");
    expect(container.textContent).not.toContain("remote.launchAndConnect");
    expect(container.textContent).not.toContain("remote.startStream");
    await act(async () => gameCover(container).click());
    expect(mocks.connect).toHaveBeenCalledOnce();
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/games/launch",
      expect.objectContaining({ body: '{"gameId":"game-1"}' }),
    );
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/start",
      expect.objectContaining({ body: '{"gameId":"game-1","quality":"standard"}' }),
    );
    const video = container.querySelector("video")!;
    expect(video.nextElementSibling).toBeNull();
    expect(container.querySelector(".remote-games")?.textContent).not.toContain("remote.stopStream");
    expect(button(container, "remote.stopStream").closest("[hidden]")).toBeNull();
    await act(async () => {
      button(container, "remote.stopStream").click();
    });
    expect(fetchMock).toHaveBeenCalledWith("/api/stream/stop", expect.objectContaining({ body: "{}" }));
    expect(close).toHaveBeenCalledOnce();
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(false);
    expect(container.querySelector("video")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("starts a stream with the quality chosen in this browser's settings", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test game", running: true }],
          more: false,
          streamGameId: null,
        }),
      };
    return { ok: true, status: 200, json: async () => ({}) };
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    const saver = container.querySelector<HTMLInputElement>('input[name="remote-stream-quality"][value="saver"]')!;
    await act(async () => saver.click());
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).streamQuality).toBe("saver");
    expect(container.textContent).toContain("remote.streamQualityHints.saver");
    await act(async () => button(container, "remote.closeSettings").click());
    await act(async () => gameCover(container).click());
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/start",
      expect.objectContaining({ body: '{"gameId":"game-1","quality":"saver"}' }),
    );
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("restarts the stream in the other quality from the stream screen", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/game/current")
      return { ok: true, status: 200, json: async () => ({ gameId: "game-1", title: "Game", quality: "standard" }) };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "stopped" }) };
    return successResponse();
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const close = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    const quality = () => button(container, "remote.streamQualityShort");
    expect(quality().disabled).toBe(true);
    await act(async () => callbacks.onConnectionState("connected"));
    const restart = button(container, "remote.switchStreamQuality");
    expect(restart.textContent).toBe("remote.streamQualities.standard");
    await act(async () => restart.click());
    expect(close).toHaveBeenCalledOnce();
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/prepare",
      expect.objectContaining({ body: '{"gameId":"game-1","confirmation":null,"quality":"saver"}' }),
    );
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/start",
      expect.objectContaining({ body: '{"gameId":"game-1","quality":"saver"}' }),
    );
    expect(mocks.connect).toHaveBeenCalledTimes(2);
    expect(container.querySelector("video")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("waits for the stop request and prevents duplicate submissions", async () => {
  let resolveStop!: (value: ReturnType<typeof successResponse>) => void;
  const pendingStop = new Promise<ReturnType<typeof successResponse>>((resolve) => {
    resolveStop = resolve;
  });
  const fetchMock = vi.fn(async (path: string) => (path === "/api/stream/stop" ? pendingStop : successResponse(true)));
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => button(container, "remote.stopStream").click());
    expect(button(container, "remote.stopStream").disabled).toBe(true);
    expect(button(container, "remote.backToGames").disabled).toBe(true);
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(true);
    await act(async () => button(container, "remote.stopStream").click());
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/stream/stop")).toHaveLength(1);
    await act(async () => resolveStop(successResponse(false)));
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["Primula's window", true],
  ["a browser", false],
] as const)("closes %s a while after the user stops its stream: %s", async (_, streamOnly) => {
  vi.useFakeTimers();
  if (streamOnly) sessionStorage.setItem("primula-remote-stream-only", "1");
  let stopped = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/stop") stopped = true;
      return successResponse(!stopped);
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    if (!streamOnly) await act(async () => button(container, "remote.openStream").click());
    await act(async () => button(container, "remote.stopStream").click());
    expect(container.textContent?.includes("remote.streamStopped")).toBe(streamOnly);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2900);
    });
    expect(mocks.requestWindowClose).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    expect(mocks.requestWindowClose).toHaveBeenCalledTimes(streamOnly ? 1 : 0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["window_closed", true],
  ["stopped", true],
  ["failed", false],
] as const)("closes Primula's window a while after the PC reports its stream %s: %s", async (endReason, closes) => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  sessionStorage.setItem("primula-remote-stream-only", "1");
  let ended = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => (ended ? successResponse(false, endReason) : successResponse())),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => callbacks.onConnectionState("connected"));
    ended = true;
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(mocks.requestWindowClose).toHaveBeenCalledTimes(closes ? 1 : 0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([500, 401, 504])("handles a stream stop failure with status %s", async (status) => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => (path === "/api/stream/stop" ? { ok: false, status } : successResponse(true))),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => button(container, "remote.stopStream").click());
    if (status === 401) {
      expect(close).toHaveBeenCalledOnce();
      expect(container.textContent).toContain("remote.pairTitle");
    } else {
      expect(close).not.toHaveBeenCalled();
      expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(true);
      expect(container.querySelector('[role="alert"]')?.textContent).toBe(
        status === 504 ? "remote.gameErrors.unknown_outcome" : "remote.stopStreamError",
      );
      expect(button(container, "remote.stopStream").disabled).toBe(false);
    }
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("loads every game page, sorts by the saved preference, and refreshes running badges", async () => {
  vi.useFakeTimers();
  localStorage.setItem("primula.remote.gameSort", JSON.stringify({ sort: "title_ascending", reversed: false }));
  let statusCalls = 0;
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games") {
      const { offset } = JSON.parse(String(init?.body)) as { offset: number };
      return {
        ok: true,
        status: 200,
        json: async () =>
          offset === 0
            ? {
                games: [
                  { gameId: "c", title: "Charlie", running: false },
                  { gameId: "a", title: "Alpha", running: false },
                ],
                more: true,
                streamGameId: null,
              }
            : { games: [{ gameId: "b", title: "Bravo", running: true }], more: false, streamGameId: null },
      };
    }
    if (path === "/api/games/status") {
      statusCalls++;
      return {
        ok: true,
        status: 200,
        json: async () =>
          statusCalls <= 2
            ? { runningGameIds: ["c"], uncertainGameIds: [], incomplete: false, streamGameId: null }
            : { runningGameIds: [], uncertainGameIds: ["c"], incomplete: false, streamGameId: null },
      };
    }
    return successResponse(false);
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const order = () =>
    [...container.querySelectorAll<HTMLElement>(".remote-game-card")].map((card) => card.dataset.gameId);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(
      fetchMock.mock.calls.filter(([path]) => path === "/api/games").map(([, init]) => JSON.parse(String(init?.body))),
    ).toEqual([{ offset: 0 }, { offset: 2 }]);
    expect(order()).toEqual(["b", "a", "c"]);
    expect(container.textContent).not.toContain("remote.previousGames");
    // Checked at once when the list is shown, but the list that loads after it is as recent.
    expect(statusCalls).toBe(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(order()).toEqual(["c", "a", "b"]);
    expect(container.querySelector('[data-game-id="b"] .remote-game-badge')).toBeNull();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(statusCalls).toBe(3);
    expect(order()).toEqual(["c", "a", "b"]);
    expect(container.querySelector('[data-game-id="c"] .remote-game-badge')).toBeNull();

    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    delete (document as { visibilityState?: unknown }).visibilityState;
    expect(statusCalls).toBe(3);

    await act(async () =>
      container.querySelector<HTMLButtonElement>('[aria-label="games.sort.switchToDescending"]')!.click(),
    );
    expect(order()).toEqual(["c", "b", "a"]);
    expect(JSON.parse(localStorage.getItem("primula.remote.gameSort")!)).toEqual({
      sort: "title_ascending",
      reversed: true,
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
    localStorage.removeItem("primula.remote.gameSort");
  }
});

it("searches remote games with desktop readings and falls back to titles and furigana", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [
            {
              gameId: "photo",
              title: "写真",
              furigana: null,
              running: false,
              searchTerms: [
                { value: "写真", priority: 0 },
                { value: "しゃしん", priority: 1 },
                { value: "shashin", priority: 3 },
              ],
            },
            {
              gameId: "title",
              title: "Shashin Story",
              furigana: null,
              running: false,
              searchTerms: [{ value: "shashin story", priority: 0 }],
            },
            { gameId: "fallback", title: "東京", furigana: "とうきょう", running: false },
          ],
          more: false,
          streamGameId: null,
        }),
      };
    return successResponse(false);
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const order = () =>
    [...container.querySelectorAll<HTMLElement>(".remote-game-card")].map((card) => card.dataset.gameId);
  try {
    await act(async () => root.render(<RemoteApp />));
    const input = container.querySelector<HTMLInputElement>('input[type="search"]')!;
    await act(async () => change(input, "ＳＨＡＳＨＩＮ"));
    expect(order()).toEqual(["title", "photo"]);
    expect(container.querySelector(".remote-games-toolbar")).toBeNull();
    await act(async () => change(input, "とうきょう"));
    expect(order()).toEqual(["fallback"]);
    await act(async () => change(input, "missing"));
    expect(order()).toEqual([]);
    expect(container.textContent).toContain("remote.searchNoResults");
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="search.clear"]')!.click());
    expect(order()).toHaveLength(3);
    expect(container.querySelector(".remote-games-toolbar")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the streamed game below its running badge and reconnects without stopping it", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "active" }) };
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [
            { gameId: "game-1", title: "Test game", running: true },
            { gameId: "game-2", title: "Other game", running: true },
          ],
          more: false,
          streamGameId: "game-1",
        }),
      };
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    const streamedCard = container.querySelector('[data-game-id="game-1"]')!;
    expect([...streamedCard.querySelectorAll(".remote-game-badge")].map((badge) => badge.textContent)).toEqual([
      "●remote.gameRunning",
      "●remote.gameStreaming",
    ]);
    expect(container.querySelector('[data-game-id="game-2"]')!.textContent).not.toContain("remote.gameStreaming");
    expect(gameCover(container).disabled).toBe(false);
    await act(async () => streamedCard.querySelector<HTMLButtonElement>(".remote-game-cover")!.click());
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/games/launch" || path === "/api/stream/start")).toBe(
      false,
    );
    expect(mocks.connect).toHaveBeenCalledOnce();
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("clears the streaming badge when the stream stops", async () => {
  vi.useFakeTimers();
  let streaming = true;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/session") return successResponse(streaming, streaming ? null : "stopped");
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: true }],
            more: false,
            streamGameId: "game-1",
          }),
        };
      return successResponse(streaming);
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.querySelector(".remote-streaming-dot")).not.toBeNull();
    streaming = false;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(container.querySelector(".remote-streaming-dot")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([false, true])("stops the old stream before switching to a game (running: %s)", async (running) => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-2", title: "Other game", running }],
          more: false,
          streamGameId: "game-1",
        }),
      };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "stopped" }) };
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    const operations = fetchMock.mock.calls
      .map(([path]) => path)
      .filter((path) => path === "/api/stream/prepare" || path === "/api/games/launch" || path === "/api/stream/start");
    expect(operations).toEqual(
      running
        ? ["/api/stream/prepare", "/api/stream/start"]
        : ["/api/stream/prepare", "/api/games/launch", "/api/stream/start"],
    );
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("does not launch another game if stopping the stream fails", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-2", title: "Other game", running: false }],
          more: false,
          streamGameId: "game-1",
        }),
      };
    if (path === "/api/stream/prepare")
      return { ok: false, status: 409, json: async () => ({ error: "remote_error" }) };
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameActionError");
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/games/launch" || path === "/api/stream/start")).toBe(
      false,
    );
    expect(mocks.connect).not.toHaveBeenCalled();
    expect(container.querySelector(".remote-games")?.textContent).not.toContain("remote.stopStream");
    expect(button(container, "remote.openStream").disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("asks before switching another device's stream and rechecks after confirmation", async () => {
  let prepares = 0;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-2", title: "Other game", running: true }],
          more: false,
          streamGameId: "game-1",
        }),
      };
    if (path === "/api/stream/prepare") {
      prepares++;
      return {
        ok: true,
        status: 200,
        json: async () =>
          prepares < 4 ? { status: "confirmation_required", confirmation: String(prepares) } : { status: "stopped" },
      };
    }
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(container.textContent).toContain("remote.switchConfirmation");
    await act(async () => button(container, "remote.cancelSwitch").click());
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/stream/start")).toBe(false);
    await act(async () => gameCover(container).click());
    await act(async () => button(container, "remote.confirmSwitch").click());
    expect(container.textContent).toContain("remote.switchConfirmation");
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/stream/start")).toBe(false);
    await act(async () => button(container, "remote.confirmSwitch").click());
    expect(fetchMock).toHaveBeenCalledWith("/api/stream/start", expect.anything());
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/prepare",
      expect.objectContaining({ body: '{"gameId":"game-2","confirmation":"2","quality":null}' }),
    );
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/stream/prepare",
      expect.objectContaining({ body: '{"gameId":"game-2","confirmation":"3","quality":null}' }),
    );
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each(["reports success", "reports denial"])(
  "force exits a running game from the list after confirmation and %s",
  async (outcome) => {
    const fetchMock = vi.fn(async (path: string) => {
      if (path === "/api/session") return successResponse(false);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [
              { gameId: "game-1", title: "Running", running: true },
              { gameId: "game-2", title: "Stopped", running: false },
            ],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/games/terminate" && outcome === "reports denial") {
        return { ok: false, status: 409, json: async () => ({ error: "game_terminate_denied" }) };
      }
      return successResponse(false);
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.spyOn(console, "error").mockImplementation(() => {});
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const terminate = () => {
      const buttons = container.querySelectorAll<HTMLButtonElement>(".remote-game-terminate");
      expect(buttons).toHaveLength(1);
      return buttons[0];
    };
    const terminateRequests = () => fetchMock.mock.calls.filter(([path]) => path === "/api/games/terminate");
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => terminate().click());
      expect(container.textContent).toContain("remote.terminateConfirmation");
      expect(container.textContent).toContain("remote.listTerminateHint");
      await act(async () => button(container, "remote.cancelExitGame").click());
      expect(container.querySelector("dialog")).toBeNull();
      expect(terminateRequests()).toHaveLength(0);
      await act(async () => terminate().click());
      await act(async () => container.querySelector<HTMLButtonElement>("dialog .remote-confirm-danger")!.click());
      expect(terminateRequests()).toEqual([
        ["/api/games/terminate", expect.objectContaining({ body: '{"gameId":"game-1"}' })],
      ]);
      if (outcome === "reports success") {
        expect(container.querySelector('[role="status"]')?.textContent).toBe("remote.gameTerminated");
      } else {
        expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.game_terminate_denied");
      }
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it.each(["notice", "status"])("reports a switched stream using %s", async (method) => {
  let switched = false;
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session" && switched)
      return {
        ok: true,
        status: 200,
        json: async () => ({
          ...unlocked,
          streamAvailable: true,
          streamEndReason: null,
          switchedStreamIds: ["old", "newer"],
        }),
      };
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-1", title: "Test", running: true }],
          more: false,
          streamGameId: "game-1",
        }),
      };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "active" }) };
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    await act(async () => {
      callbacks.onStreamIdentity("old");
      switched = true;
      if (method === "notice") callbacks.onStreamSwitched();
      else callbacks.onError(new Error("Connection lost"));
    });
    expect(container.textContent).toContain("remote.streamSwitched");
    expect(container.querySelector(".remote-games")!.parentElement!.hidden).toBe(false);
    expect(container.textContent).not.toContain("remote.connectionError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("leaves streaming stopped when launching the new game fails", async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === "/api/session") return successResponse(true);
    if (path === "/api/games")
      return {
        ok: true,
        status: 200,
        json: async () => ({
          games: [{ gameId: "game-2", title: "Other game", running: false }],
          more: false,
          streamGameId: "game-1",
        }),
      };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "stopped" }) };
    if (path === "/api/games/launch") return { ok: false, status: 504 };
    return successResponse(true);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => gameCover(container).click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.timeout");
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/stream/start")).toBe(false);
    expect(container.textContent).not.toContain("remote.stopStream");
    expect(mocks.connect).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows which foreground check failed above the video", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => {
      button(container, "remote.connect").click();
    });
    const video = container.querySelector("video")!;
    for (const code of [
      "pc_locked",
      "foreground_request_denied",
      "foreground_activation_timeout",
      "foreground_lost",
      "foreground_mouse_busy",
      "foreground_cursor_unavailable",
      "foreground_input_failed",
    ]) {
      await act(async () => {
        callbacks.onInputResult({ ok: false, error: code });
      });
      const alert = container.querySelector('[role="alert"]')!;
      expect(alert.textContent).toBe(`remote.inputError: remote.focusErrors.${code}`);
      expect(alert.compareDocumentPosition(video) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(video.nextElementSibling).toBeNull();
    }
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows stream statistics and measured presentation fps", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return {
      sendInput: vi.fn(),
      close: vi.fn(),
      getReceivedStats: vi.fn().mockResolvedValue({ samples: [], remoteAddress: null, video: null }),
    };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    const video = container.querySelector("video")!;
    let frameCallback!: VideoFrameRequestCallback;
    const request = vi.fn((callback: VideoFrameRequestCallback) => {
      frameCallback = callback;
      return 42;
    });
    const cancel = vi.fn();
    Object.defineProperties(video, {
      videoWidth: { configurable: true, value: 1280 },
      videoHeight: { configurable: true, value: 720 },
      requestVideoFrameCallback: { configurable: true, value: request },
      cancelVideoFrameCallback: { configurable: true, value: cancel },
    });
    vi.useFakeTimers();
    const statsButton = button(container, "remote.showStreamStats");
    await act(async () => statsButton.click());
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("1280 × 720");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.videoInfoWaiting");
    frameCallback(performance.now(), { presentedFrames: 100 } as VideoFrameCallbackMetadata);
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    frameCallback(performance.now(), { presentedFrames: 115 } as VideoFrameCallbackMetadata);
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("15.0 fps");
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("0.0 fps");
    await act(async () => button(container, "remote.hideStreamStats").click());
    expect(container.querySelector(".remote-stream-stats")).toBeNull();
    expect(cancel).toHaveBeenCalledWith(42);
    const calls = request.mock.calls.length;
    frameCallback(performance.now(), { presentedFrames: 200 } as VideoFrameCallbackMetadata);
    expect(request).toHaveBeenCalledTimes(calls);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the clock on the stream as chosen in the settings", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const clock = () => container.querySelector<HTMLElement>(".remote-info-layer .remote-info");
  const outsideInfo = () => container.querySelector<HTMLElement>(".remote-info-outside");
  const choose = (setting: "expanded" | "normal", mode: string) =>
    act(async () =>
      container.querySelector<HTMLInputElement>(`input[name="remote-${setting}-info"][value="${mode}"]`)!.click(),
    );
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { configurable: true, value: 1600 },
      videoHeight: { configurable: true, value: 900 },
    });
    // The game fills the video, leaving no black bar.
    vi.spyOn(video, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 800, 450));
    expect(clock()).toBeNull();
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 0, 1, 9, 5, 59));
    await act(async () => button(container, "remote.settings").click());
    await choose("normal", "overlay");
    expect(loadSettings().normalInfo).toBe("overlay");
    expect(clock()?.textContent).toBe("09:05");
    expect(clock()?.style.visibility).toBe("");
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    expect(clock()?.textContent).toBe("09:06");
    expect(clock()?.style.fontSize).toBe("0.9rem");
    const size = container.querySelector<HTMLInputElement>('input[aria-label="remote.infoSize"]')!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(size, "200");
      size.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(loadSettings().infoSize).toBe(200);
    expect(clock()?.style.fontSize).toBe("1.8rem");
    await choose("normal", "outside");
    expect(clock()).toBeNull();
    expect(outsideInfo()?.textContent).toBe("09:06");
    await act(async () => button(container, "remote.closeSettings").click());
    // The expanded view has its own setting.
    await act(async () => button(container, "remote.expand").click());
    expect(outsideInfo()).toBeNull();
    expect(clock()).toBeNull();
    await choose("expanded", "overlay");
    expect(clock()?.style.visibility).toBe("");
    await choose("expanded", "blackBar");
    expect(clock()?.style.visibility).toBe("hidden");
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(clock()).toBeNull();
    expect(outsideInfo()?.textContent).toBe("09:06");
    await choose("normal", "none");
    expect(outsideInfo()).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the streamed game's playtime with the clock and keeps the game when reading it fails", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  let current: object = { ok: true, status: 200, json: async () => ({ gameId: "game-1", title: "Game" }) };
  const answer = (sessionPlaytimeSeconds: number, totalPlaytimeSeconds: number) => ({
    ok: true,
    status: 200,
    json: async () => ({ gameId: "game-1", title: "Game", sessionPlaytimeSeconds, totalPlaytimeSeconds }),
  });
  const fetchMock = vi.fn(async (path: string) => (path === "/api/game/current" ? current : successResponse()));
  const reads = () => fetchMock.mock.calls.filter(([path]) => path === "/api/game/current").length;
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  localStorage.setItem("primula.remote.settings", JSON.stringify({ normalInfo: "outside" }));
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const playtime = () => container.querySelector(".remote-info-outside .remote-info-playtime")?.textContent;
  const choose = (mode: string) =>
    act(async () =>
      container.querySelector<HTMLInputElement>(`input[name="remote-info-playtime"][value="${mode}"]`)!.click(),
    );
  const minute = () => act(async () => vi.advanceTimersByTimeAsync(60_000));
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    const initial = reads();
    await minute();
    expect(reads()).toBe(initial);
    // An older PC sends no playtime.
    await choose("session");
    expect(reads()).toBe(initial + 1);
    expect(playtime()).toBeUndefined();
    current = answer(4_980, 45_240);
    await minute();
    expect(playtime()).toBe("1h23m");
    await choose("total");
    expect(playtime()).toBe("12h34m");
    current = { ok: false, status: 423, json: async () => ({ error: "locked" }) };
    await minute();
    expect(playtime()).toBe("12h34m");
    expect(container.querySelector("video")).not.toBeNull();
    // The playtime can be shown without the clock, but where to show nothing cannot be chosen.
    const place = container.querySelector<HTMLInputElement>('input[name="remote-normal-info"]')!;
    await act(async () =>
      container.querySelector<HTMLInputElement>('input[name="remote-show-clock"][value="off"]')!.click(),
    );
    expect(container.querySelector(".remote-info-outside")?.textContent).toBe("12h34m");
    expect(place.disabled).toBe(false);
    await choose("none");
    expect(container.querySelector(".remote-info-outside")).toBeNull();
    expect(place.disabled).toBe(true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("indicates when presentation fps is unavailable and clears stale info on disconnect", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return {
      sendInput: vi.fn(),
      close: vi.fn(),
      getReceivedStats: vi.fn().mockResolvedValue({ samples: [], remoteAddress: null, video: null }),
    };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { configurable: true, value: 1920 },
      videoHeight: { configurable: true, value: 1080 },
      requestVideoFrameCallback: { configurable: true, value: undefined },
    });
    await act(async () => button(container, "remote.showStreamStats").click());
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("1920 × 1080");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.videoFpsUnavailable");
    await act(async () => button(container, "remote.disconnect").click());
    expect(container.querySelector(".remote-stream-stats")?.textContent).not.toContain("1920 × 1080");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.videoInfoWaiting");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows measured video and audio bitrates and reports stats failures", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  const samples = [
    [
      { id: "v", kind: "video", bytes: 1000, timestamp: 1000 },
      { id: "a", kind: "audio", bytes: 100, timestamp: 1000 },
    ],
    [
      { id: "v", kind: "video", bytes: 501000, timestamp: 2000 },
      { id: "a", kind: "audio", bytes: 16100, timestamp: 2000 },
    ],
  ];
  const getReceivedStats = vi
    .fn()
    .mockResolvedValueOnce({ samples: samples[0], remoteAddress: "192.168.1.10", video: null })
    .mockResolvedValueOnce({
      samples: samples[1],
      remoteAddress: "100.101.102.103",
      video: { packetsLost: 12, nackCount: 3, pliCount: 1, freezeCount: 2, framesDropped: null },
    })
    .mockRejectedValueOnce(new Error("stats unavailable"))
    .mockResolvedValueOnce({ samples: samples[0], remoteAddress: null, video: null })
    .mockResolvedValueOnce({ samples: samples[1], remoteAddress: null, video: null });
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn(), getReceivedStats };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    vi.useFakeTimers();
    await act(async () => button(container, "remote.showStreamStats").click());
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("192.168.1.10");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("4.00 Mbps");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("128.0 kbps");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("100.101.102.103");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.videoPacketsLost: 12");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain(
      "remote.videoRecoveryRequests: 3 / 1",
    );
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.videoFreezes: 2 / -");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.streamStatsError");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).not.toContain("remote.streamStatsError");
    expect(container.querySelector(".remote-stream-stats")?.textContent).not.toContain("4.00 Mbps");
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("remote.remoteAddressUnavailable");
    expect(container.querySelector(".remote-stream-stats")?.textContent).not.toContain("100.101.102.103");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.querySelector(".remote-stream-stats")?.textContent).toContain("4.00 Mbps");
    await act(async () => button(container, "remote.hideStreamStats").click());
    const calls = getReceivedStats.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(getReceivedStats).toHaveBeenCalledTimes(calls);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("clears an input error only after a successful positional operation", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () =>
      callbacks.onInputResult({ ok: false, error: "The selected game window is covered at the input position" }),
    );
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("The selected game window is covered");
    await act(async () => callbacks.onInputResult({ ok: true, error: null, action: "up" }));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("The selected game window is covered");
    await act(async () => callbacks.onInputResult({ ok: true, error: null, action: "click" }));
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("keeps unrelated errors when input recovers", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => (path === "/api/game/exit/prepare" ? { ok: false, status: 500 } : successResponse())),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () =>
      callbacks.onInputResult({ ok: false, error: "The selected game window is covered at the input position" }),
    );
    await act(async () => button(container, "remote.exitGame").click());
    expect(container.querySelectorAll('[role="alert"]')).toHaveLength(2);
    await act(async () => callbacks.onInputResult({ ok: true, error: null, action: "move" }));
    expect([...container.querySelectorAll('[role="alert"]')].map((item) => item.textContent)).toEqual([
      "remote.gameExitError",
    ]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("ignores successful input from an old connection", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const callbacks: RemoteConnectionEvents[] = [];
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks.push(events);
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => button(container, "remote.backToGames").click());
    await act(async () => button(container, "remote.openStream").click());
    expect(callbacks).toHaveLength(2);
    await act(async () => callbacks[1].onInputResult({ ok: false, error: "Not focused" }));
    await act(async () => callbacks[0].onInputResult({ ok: true, error: null, action: "click" }));
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.inputError: Not focused");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("sends this device's stream volume whenever it gains control or changes it", async () => {
  localStorage.setItem("primula.remote.settings", JSON.stringify({ streamVolume: 200 }));
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  let callbacks!: RemoteConnectionEvents;
  const setStreamVolume = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), setStreamVolume, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => callbacks.onConnectionState("connected"));
    expect(setStreamVolume).not.toHaveBeenCalled();
    await act(async () => callbacks.onInputState(true));
    expect(setStreamVolume).toHaveBeenCalledWith(200);
    await act(async () => button(container, "remote.hostVolume.short").click());
    const slider = container.querySelector<HTMLInputElement>('input[aria-label="remote.hostVolume.streamVolume"]')!;
    expect(slider.value).toBe("200");
    await act(async () => change(slider, "250"));
    expect(setStreamVolume).toHaveBeenLastCalledWith(250);
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).streamVolume).toBe(250);
    setStreamVolume.mockClear();
    await act(async () => callbacks.onInputState(false));
    await act(async () => button(container, "remote.hostVolume.resetStreamVolume").click());
    expect(setStreamVolume).not.toHaveBeenCalled();
    await act(async () => callbacks.onInputState(true));
    expect(setStreamVolume).toHaveBeenCalledWith(100);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("sends text and editing keys from the text input panel only while controlling the game", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    expect(button(container, "remote.textInput").disabled).toBe(true);
    await act(async () => {
      callbacks.onInputState(true);
    });
    const panel = () => container.querySelector<HTMLFormElement>(".remote-text-panel");
    await act(async () => button(container, "remote.textInput").click());
    const input = panel()!.querySelector<HTMLInputElement>("input[type=text]")!;
    expect(button(container, "remote.sendText").disabled).toBe(true);
    await act(async () => {
      button(container, "remote.editKeyNames.backspace").click();
      button(container, "remote.editKeyNames.left").click();
    });
    expect(sendInput.mock.calls.map(([value]) => value)).toEqual([
      { action: "key", key: "backspace" },
      { action: "key", key: "left" },
    ]);
    sendInput.mockClear();
    await act(async () => change(input, "あ\nb😀"));
    await act(async () => button(container, "remote.sendText").click());
    expect(sendInput).toHaveBeenCalledWith({ action: "text", text: "あb😀" }, 0);
    expect(panel()).not.toBeNull();
    expect(input.value).toBe("");
    const viewport = Object.assign(new EventTarget(), {
      width: 800,
      height: 300,
      offsetTop: 40,
      offsetLeft: 0,
      scale: 1,
    });
    vi.stubGlobal("visualViewport", viewport);
    Object.defineProperty(document.documentElement, "clientHeight", { configurable: true, value: 700 });
    const streamDisplay = container.querySelector<HTMLElement>(".remote-display")!;
    try {
      await act(async () => button(container, "remote.closeTextInput").click());
      await act(async () => button(container, "remote.textInput").click());
      expect(streamDisplay.classList.contains("keyboard")).toBe(true);
      expect(streamDisplay.style.top).toBe("40px");
      expect(streamDisplay.style.height).toBe("300px");
      await act(async () => callbacks.onInputResult({ ok: false, error: "Not focused" }));
      expect(streamDisplay.querySelector(".remote-display-error")?.textContent).toBe("remote.inputError: Not focused");
      viewport.height = 650;
      await act(async () => {
        viewport.dispatchEvent(new Event("resize"));
      });
      expect(streamDisplay.classList.contains("keyboard")).toBe(false);
      viewport.height = 300;
      await act(async () => {
        viewport.dispatchEvent(new Event("resize"));
      });
      expect(streamDisplay.classList.contains("keyboard")).toBe(true);
      await act(async () => button(container, "remote.closeTextInput").click());
      expect(streamDisplay.classList.contains("keyboard")).toBe(false);
      expect(streamDisplay.style.top).toBe("");
    } finally {
      delete (document.documentElement as { clientHeight?: unknown }).clientHeight;
    }
    await act(async () => button(container, "remote.textInput").click());
    await act(async () => button(container, "remote.closeTextInput").click());
    expect(panel()).toBeNull();
    await act(async () => button(container, "remote.textInput").click());
    expect(panel()).not.toBeNull();
    await act(async () => {
      callbacks.onInputState(false);
    });
    expect(panel()).toBeNull();
    expect(button(container, "remote.textInput").disabled).toBe(true);
    expect(sendInput).toHaveBeenCalledTimes(1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("blocks input until a dialog image is displayed and restores game coordinates afterwards", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    const media = video.srcObject;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, right: 100, bottom: 100, width: 100, height: 100 }) },
    });
    await act(async () => {
      pointer(video, "pointerdown", 10, 50, 50, "mouse");
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "down", x: 0.5, y: 0.5 }, 0);
    await act(async () => {
      callbacks.onDialog({ view: 1, status: "pending", image: null });
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "up" }, 0);
    sendInput.mockClear();
    await act(async () => {
      pointer(video, "pointerdown", 1, 50, 50);
      pointer(video, "pointerup", 1, 50, 50);
    });
    expect(sendInput).not.toHaveBeenCalled();
    await act(async () => {
      callbacks.onDialog({ view: 1, status: "image", image: "YQ==" });
    });
    const image = container.querySelector<HTMLImageElement>(".remote-dialog-overlay img")!;
    Object.defineProperties(image, { naturalWidth: { value: 200 }, naturalHeight: { value: 100 } });
    await act(async () => {
      image.dispatchEvent(new Event("load"));
    });
    await act(async () => {
      pointer(video, "pointerdown", 2, 75, 50);
      pointer(video, "pointerup", 2, 75, 50);
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "click", x: 0.75, y: 0.5 }, 1);
    await act(async () => {
      callbacks.onDialog({ view: 1, status: "unavailable", image: null });
    });
    expect(container.textContent).toContain("remote.dialogUnavailable");
    sendInput.mockClear();
    await act(async () => {
      pointer(video, "pointerdown", 4, 50, 50);
      pointer(video, "pointerup", 4, 50, 50);
    });
    expect(sendInput).not.toHaveBeenCalled();
    await act(async () => {
      callbacks.onDialog({ view: 2, status: "game", image: null });
    });
    expect(container.querySelector(".remote-dialog-overlay")).toBeNull();
    await act(async () => {
      pointer(video, "pointerdown", 3, 50, 50);
      pointer(video, "pointerup", 3, 50, 50);
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "click", x: 0.5, y: 0.5 }, 2);
    expect(video.srcObject).toBe(media);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("lists the game's menu bar only over the game and opens the chosen menu", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const menuBar = [
    { label: "ファイル(F)", enabled: true },
    { label: "編集(E)", enabled: false },
    { label: "", enabled: true },
  ];
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    expect(container.textContent).not.toContain("remote.menuBar.short");
    await act(async () => {
      callbacks.onDialog({ view: 1, status: "game", image: null, menuBar });
    });
    await act(async () => button(container, "remote.menuBar.short").click());
    const panel = container.querySelector<HTMLElement>('[aria-label="remote.menuBar.title"]')!;
    const items = [...panel.querySelectorAll<HTMLButtonElement>(".remote-menu-bar-items button")];
    expect(items.map((item) => [item.textContent, item.disabled])).toEqual([
      ["ファイル(F)", false],
      ["編集(E)", true],
      ["remote.menuBar.unnamed", false],
    ]);
    await act(async () => items[2].click());
    expect(sendInput).toHaveBeenLastCalledWith({ action: "openmenu", index: 2 }, 1);
    expect(container.querySelector('[aria-label="remote.menuBar.title"]')).toBeNull();
    await act(async () => button(container, "remote.menuBar.short").click());
    await act(async () => {
      callbacks.onDialog({ view: 2, status: "pending", image: null, menuBar });
    });
    expect(container.querySelector('[aria-label="remote.menuBar.title"]')).toBeNull();
    expect(container.textContent).not.toContain("remote.menuBar.short");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows a close button only while a game menu is displayed and controlled", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onDialog({ view: 1, status: "image", image: "YQ==" });
    });
    expect(container.textContent).not.toContain("remote.closeMenu");
    await act(async () => {
      callbacks.onDialog({ view: 2, status: "image", image: "Yg==", menu: true });
    });
    expect(container.querySelector(".remote-dialog-overlay img")?.getAttribute("alt")).toBe("remote.gameMenu");
    expect(container.textContent).not.toContain("remote.closeMenu");
    await act(async () => {
      callbacks.onInputState(true);
    });
    const image = container.querySelector<HTMLImageElement>(".remote-dialog-overlay img")!;
    await act(async () => {
      image.dispatchEvent(new Event("load"));
    });
    await act(async () => button(container, "remote.closeMenu").click());
    expect(sendInput).toHaveBeenLastCalledWith({ action: "closemenu" }, 2);
    await act(async () => {
      callbacks.onDialog({ view: 3, status: "game", image: null });
    });
    expect(container.textContent).not.toContain("remote.closeMenu");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows a restore button only while the game window is minimized", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  const restoreWindow = vi.fn();
  const takeControl = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, restoreWindow, takeControl, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const overlay = () => container.querySelector<HTMLElement>(".remote-minimized");
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onControlChannel(true);
      callbacks.onDialog({ view: 1, status: "minimized", image: null });
    });
    expect(overlay()?.textContent).toContain("remote.gameMinimized");
    expect(overlay()?.textContent).toContain("remote.restoreWindowNeedsControl");
    await act(async () => button(overlay()!, "remote.takeControl").click());
    expect(takeControl).toHaveBeenCalledOnce();
    await act(async () => {
      callbacks.onInputState(true);
    });
    await act(async () => button(overlay()!, "remote.restoreWindow").click());
    expect(restoreWindow).toHaveBeenCalledOnce();
    await act(async () => {
      callbacks.onInputResult({ ok: false, error: "restore_failed", action: "restore" });
    });
    expect(container.textContent).toContain("remote.restoreWindowError");
    await act(async () => {
      callbacks.onDialog({ view: 2, status: "game", image: null });
    });
    expect(overlay()).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("expands the existing video and restores controls on three-finger input", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    const media = video.srcObject;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, width: 100, height: 100 }) },
    });
    await act(async () => button(container, "remote.expand").click());
    expect(video.closest(".remote-display")?.classList.contains("expanded")).toBe(true);
    expect(container.querySelector("[inert]")).not.toBeNull();
    expect(video.srcObject).toBe(media);
    await act(async () => {
      pointer(video, "pointerdown", 1, 50, 50);
      pointer(video, "pointerdown", 2, 60, 50);
      pointer(video, "pointerdown", 3, 70, 50);
      pointer(video, "pointerup", 1, 50, 50);
      pointer(video, "pointerup", 2, 60, 50);
      pointer(video, "pointerup", 3, 70, 50);
    });
    expect(video.closest(".remote-display")?.classList.contains("expanded")).toBe(false);
    expect(container.querySelector("[inert]")).toBeNull();
    expect(sendInput.mock.calls.map(([value]) => value.action)).toEqual(["down", "up"]);
    expect(video.srcObject).toBe(media);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  [undefined, "video", 3, "pointerup", false],
  ["expanded", "video", 3, "pointerup", true],
  ["expanded", "bar", 3, "pointerup", true],
  ["expanded", "video", 4, "pointerup", false],
  ["expanded", "bar", 5, "pointerup", false],
  ["expanded", "video", 3, "pointercancel", false],
] as const)(
  "opens the %s display on a tap on the %s with %s fingers ending in %s (expands: %s)",
  async (mode, place, fingers, release, expands) => {
    if (mode) localStorage.setItem("primula.remote.settings", JSON.stringify({ threeFingerDisplay: mode }));
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse(true)));
    vi.stubGlobal("MediaStream", FakeMediaStream);
    let callbacks!: RemoteConnectionEvents;
    const sendInput = vi.fn();
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput, close: vi.fn() };
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      await act(async () => {
        callbacks.onInputState(true);
      });
      const video = container.querySelector("video")!;
      Object.defineProperties(video, {
        videoWidth: { value: 100 },
        videoHeight: { value: 100 },
        setPointerCapture: { value: vi.fn() },
        getBoundingClientRect: { value: () => ({ left: 0, top: 0, width: 100, height: 100 }) },
      });
      const target = place === "video" ? video : container.querySelector<HTMLElement>(".remote-stream-bar")!;
      // Browsers render a state change before the video handles the same touch, so reproduce that order.
      const render = () => flushSync(() => {});
      document.addEventListener("pointerdown", render, true);
      document.addEventListener("pointerup", render, true);
      const ids = Array.from({ length: fingers }, (_, index) => index + 1);
      await act(async () => {
        for (const id of ids) pointer(target, "pointerdown", id, 40 + id * 10, 50);
        for (const id of ids) pointer(target, release, id, 40 + id * 10, 50);
      });
      document.removeEventListener("pointerdown", render, true);
      document.removeEventListener("pointerup", render, true);
      expect(video.closest(".remote-display")?.classList.contains("expanded")).toBe(expands);
      // The first touch on the video is sent at once and is withdrawn when the third finger arrives.
      if (mode) {
        expect(sendInput.mock.calls.map(([value]) => value.action)).toEqual(place === "video" ? ["down", "up"] : []);
      }
      const sent = sendInput.mock.calls.length;
      await act(async () => {
        pointer(video, "pointerdown", 9, 50, 50);
        pointer(video, "pointerup", 9, 50, 50);
      });
      expect(sendInput.mock.calls.slice(sent).map(([value]) => value.action)).toEqual(["click"]);
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it.each([
  [3, 499, false],
  [3, 500, true],
  [4, 500, false],
] as const)(
  "opens the display while %s fingers are held for %sms (expands: %s)",
  async (fingers, duration, expands) => {
    vi.useFakeTimers();
    localStorage.setItem("primula.remote.settings", JSON.stringify({ threeFingerDisplay: "expanded" }));
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse(true)));
    vi.stubGlobal("MediaStream", FakeMediaStream);
    let callbacks!: RemoteConnectionEvents;
    const sendInput = vi.fn();
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput, close: vi.fn() };
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      await act(async () => {
        callbacks.onInputState(true);
      });
      const video = container.querySelector("video")!;
      Object.defineProperties(video, {
        videoWidth: { value: 100 },
        videoHeight: { value: 100 },
        setPointerCapture: { value: vi.fn() },
        getBoundingClientRect: { value: () => ({ left: 0, top: 0, width: 100, height: 100 }) },
      });
      const ids = Array.from({ length: fingers }, (_, index) => index + 1);
      const expanded = () => video.closest(".remote-display")?.classList.contains("expanded");
      await act(async () => {
        for (const id of ids) pointer(video, "pointerdown", id, 40 + id * 10, 50);
        await vi.advanceTimersByTimeAsync(duration);
      });
      expect(expanded()).toBe(expands);
      // Fingers added after the hold opened the display neither exit it nor reach the game.
      await act(async () => {
        pointer(video, "pointerdown", 8, 30, 50);
        for (const id of [...ids, 8]) pointer(video, "pointerup", id, 40 + id * 10, 50);
      });
      expect(expanded()).toBe(expands);
      expect(sendInput.mock.calls.map(([value]) => value.action)).toEqual(["down", "up"]);
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it.each([
  [3, "pointerup", 0, true],
  [4, "pointerup", 0, false],
  [5, "pointerup", 0, false],
  [3, "pointercancel", 0, false],
  [3, "hold", 500, true],
] as const)(
  "exits the expanded view on %s fingers ending in %s after %sms (exits: %s)",
  async (fingers, release, duration, exits) => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse(true)));
    vi.stubGlobal("MediaStream", FakeMediaStream);
    mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      const video = container.querySelector("video")!;
      Object.defineProperty(video, "setPointerCapture", { value: vi.fn() });
      await act(async () => button(container, "remote.expand").click());
      const expanded = () => video.closest(".remote-display")?.classList.contains("expanded");
      expect(expanded()).toBe(true);
      const ids = Array.from({ length: fingers }, (_, index) => index + 1);
      await act(async () => {
        for (const id of ids) pointer(video, "pointerdown", id, 40 + id * 10, 50);
        await vi.advanceTimersByTimeAsync(duration);
      });
      // A held gesture exits before its fingers are released.
      expect(expanded()).toBe(release !== "hold");
      await act(async () => {
        for (const id of ids) pointer(video, release === "pointercancel" ? release : "pointerup", id, 40 + id * 10, 50);
      });
      expect(expanded()).toBe(!exits);
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("fits browser expansion to the visible viewport while zoomed and removes the overrides on exit", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const viewport = Object.assign(new EventTarget(), { offsetLeft: 45, offsetTop: 80, width: 200, height: 350 });
  vi.stubGlobal("visualViewport", viewport);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    const display = container.querySelector<HTMLDivElement>(".remote-display")!;
    await act(async () => button(container, "remote.expand").click());
    expect([display.style.left, display.style.top, display.style.width, display.style.height]).toEqual([
      "45px",
      "80px",
      "200px",
      "350px",
    ]);
    Object.assign(viewport, { offsetLeft: 15, offsetTop: 20, width: 350, height: 200 });
    await act(async () => {
      viewport.dispatchEvent(new Event("resize"));
      viewport.dispatchEvent(new Event("scroll"));
    });
    expect([display.style.left, display.style.top, display.style.width, display.style.height]).toEqual([
      "15px",
      "20px",
      "350px",
      "200px",
    ]);
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect([display.style.left, display.style.top, display.style.width, display.style.height]).toEqual([
      "",
      "",
      "",
      "",
    ]);
    await act(async () => {
      viewport.dispatchEvent(new Event("resize"));
    });
    expect(display.style.width).toBe("");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("maps horizontal and vertical black bars to the center only when enabled", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    let box = { left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 };
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => box },
    });
    const option = [...container.querySelectorAll("label")]
      .find((label) => label.textContent === "remote.blackBarClick")!
      .querySelector<HTMLInputElement>("input")!;
    expect(option.checked).toBe(true);
    await act(async () => {
      pointer(video, "pointerdown", 1, 10, 50);
      pointer(video, "pointerup", 1, 10, 50);
    });
    expect(sendInput).toHaveBeenCalledWith({ action: "click", x: 0.5, y: 0.5 }, 0);
    sendInput.mockClear();
    await act(async () => option.click());
    await act(async () => {
      pointer(video, "pointerdown", 1, 10, 50);
      pointer(video, "pointerup", 1, 10, 50);
    });
    expect(sendInput).not.toHaveBeenCalled();
    await act(async () => option.click());
    await act(async () => {
      pointer(video, "pointerdown", 2, 10, 50);
      pointer(video, "pointerup", 2, 10, 50);
      pointer(video, "pointerdown", 3, 190, 50);
      pointer(video, "pointerup", 3, 190, 50);
    });
    box = { left: 0, top: 0, right: 100, bottom: 200, width: 100, height: 200 };
    await act(async () => {
      pointer(video, "pointerdown", 4, 50, 10);
      pointer(video, "pointerup", 4, 50, 10);
      pointer(video, "pointerdown", 5, 50, 190);
      pointer(video, "pointerup", 5, 50, 190);
      pointer(video, "pointerdown", 6, 50, 75);
      pointer(video, "pointerup", 6, 50, 75);
      pointer(video, "pointerdown", 7, -1, 10);
      pointer(video, "pointerup", 7, -1, 10);
    });
    expect(sendInput.mock.calls.map(([value]) => value)).toEqual([
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.25 },
    ]);
    vi.useFakeTimers();
    await act(async () => {
      pointer(video, "pointerdown", 8, 50, 10);
      vi.advanceTimersByTime(600);
      pointer(video, "pointerup", 8, 50, 10);
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "right", x: 0.5, y: 0.5 }, 0);
    expect(sendInput).toHaveBeenCalledTimes(6);
    await act(async () => {
      pointer(video, "pointerdown", 9, 50, 10);
      pointer(video, "pointermove", 9, 50, 45);
      pointer(video, "pointerup", 9, 50, 45);
    });
    expect(sendInput).toHaveBeenLastCalledWith({ action: "scroll", x: 0.5, y: 0.5, delta: 120 }, 0);
    expect(sendInput).toHaveBeenCalledTimes(7);
    await act(async () => option.click());
    await act(async () => {
      pointer(video, "pointerdown", 10, 50, 10);
      vi.advanceTimersByTime(600);
      pointer(video, "pointermove", 10, 50, 45);
      pointer(video, "pointerup", 10, 50, 45);
    });
    expect(sendInput).toHaveBeenCalledTimes(7);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("maps black-bar input to the nearest point of the game when chosen", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    let box = { left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 };
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => box },
    });
    const target = (value: string) =>
      container.querySelector<HTMLInputElement>(`input[name="remote-black-bar-target"][value="${value}"]`)!;
    expect(target("center").checked).toBe(true);
    await act(async () => target("nearest").click());
    expect(JSON.parse(localStorage.getItem("primula.remote.settings")!).blackBarTarget).toBe("nearest");
    const wheel = (x: number, y: number) =>
      video.dispatchEvent(
        new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: x, clientY: y, deltaY: 1 }),
      );
    await act(async () => {
      pointer(video, "pointerdown", 1, 10, 30);
      pointer(video, "pointerup", 1, 10, 30);
      pointer(video, "pointerdown", 2, 190, 80);
      pointer(video, "pointerup", 2, 190, 80);
      wheel(10, 30);
      box = { left: 0, top: 0, right: 100, bottom: 200, width: 100, height: 200 };
      pointer(video, "pointerdown", 3, 20, 10);
      pointer(video, "pointerup", 3, 20, 10);
      pointer(video, "pointerdown", 4, 70, 190);
      pointer(video, "pointerup", 4, 70, 190);
      pointer(video, "pointerdown", 5, -1, 10);
      pointer(video, "pointerup", 5, -1, 10);
    });
    expect(sendInput.mock.calls.map(([value]) => value)).toEqual([
      { action: "click", x: 0, y: 0.3 },
      { action: "click", x: 1, y: 0.8 },
      { action: "scroll", x: 0, y: 0.3, delta: -120 },
      { action: "click", x: 0.2, y: 0 },
      { action: "click", x: 0.7, y: 1 },
    ]);
    const option = [...container.querySelectorAll("label")]
      .find((label) => label.textContent === "remote.blackBarClick")!
      .querySelector<HTMLInputElement>("input")!;
    await act(async () => option.click());
    expect(target("nearest").disabled).toBe(true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("warns that scrolling may not work only when the PC reports no mouse wheel", async () => {
  let wheel: { mouseWheel?: boolean } = {};
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) =>
      path === "/api/game/current"
        ? { ok: true, status: 200, json: async () => ({ gameId: "game-1", title: "Game", ...wheel }) }
        : successResponse(),
    ),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const reconnect = async () => {
    await act(async () => callbacks.onConnectionState("disconnected"));
    await act(async () => callbacks.onConnectionState("connected"));
  };
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => callbacks.onConnectionState("connected"));
    expect(container.textContent).not.toContain("remote.wheelMissing");
    wheel = { mouseWheel: true };
    await reconnect();
    expect(container.textContent).not.toContain("remote.wheelMissing");
    wheel = { mouseWheel: false };
    await reconnect();
    expect(container.textContent).toContain("remote.wheelMissing");
    await act(async () => button(container, "remote.dismissWheelMissing").click());
    expect(container.textContent).not.toContain("remote.wheelMissing");
    await reconnect();
    expect(container.textContent).not.toContain("remote.wheelMissing");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("uses a black-bar position saved per game before the fallback, and lists and deletes them", async () => {
  localStorage.setItem(
    "primula.remote.settings",
    JSON.stringify({
      blackBarTarget: "nearest",
      blackBarPoints: { "game-2": { x: 0.1, y: 0.1, title: "Game Two" }, broken: { x: 2, y: 0, title: null } },
    }),
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) =>
      path === "/api/game/current"
        ? { ok: true, status: 200, json: async () => ({ gameId: "game-1", title: "Game One" }) }
        : successResponse(),
    ),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const stored = () => JSON.parse(localStorage.getItem("primula.remote.settings")!);
  const listed = () =>
    [...container.querySelectorAll(".remote-black-bar-point-list li")].map(
      (item) => item.querySelector(".remote-black-bar-point-title")!.textContent,
    );
  const tapBar = async (id: number) => {
    await act(async () => {
      pointer(video, "pointerdown", id, 10, 50);
      pointer(video, "pointerup", id, 10, 50);
    });
    return sendInput.mock.lastCall?.[0];
  };
  let video!: HTMLVideoElement;
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.settings").click());
    expect(listed()).toEqual(["Game Two"]);
    expect(button(container, "remote.pickBlackBarPoint").disabled).toBe(true);
    expect(container.textContent).toContain("remote.pickBlackBarPointUnavailable");
    await act(async () => button(container, "remote.closeSettings").click());
    await act(async () => button(container, "remote.openStream").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onInputState(true);
    });
    video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 }) },
    });
    expect(await tapBar(1)).toEqual({ action: "click", x: 0, y: 0.5 });
    await act(async () => button(container, "remote.settings").click());
    expect(container.textContent).toContain("remote.blackBarPointCurrentUnset");
    await act(async () => button(container, "remote.pickBlackBarPoint").click());
    const settings = container.querySelector<HTMLElement>(".remote-settings")!;
    expect(settings.hidden).toBe(true);
    expect(container.querySelector(".remote-pick-banner")?.textContent).toContain("remote.pickBlackBarPointHint");
    sendInput.mockClear();
    await act(async () => {
      pointer(video, "pointerdown", 2, 10, 20);
      pointer(video, "pointerup", 2, 10, 20);
    });
    expect(container.querySelector(".remote-pick-banner")).not.toBeNull();
    await act(async () => {
      pointer(video, "pointerdown", 3, 130, 20);
      pointer(video, "pointerup", 3, 130, 20);
    });
    expect(sendInput).not.toHaveBeenCalled();
    expect(container.querySelector(".remote-pick-banner")).toBeNull();
    expect(settings.hidden).toBe(false);
    expect(container.textContent).toContain("remote.blackBarPointCurrent");
    expect(stored().blackBarPoints).toEqual({
      "game-1": { x: 0.8, y: 0.2, title: "Game One" },
      "game-2": { x: 0.1, y: 0.1, title: "Game Two" },
    });
    expect(listed()).toEqual(["Game One", "Game Two"]);
    await act(async () => button(container, "remote.pickBlackBarPoint").click());
    await act(async () => button(container, "remote.cancelPickBlackBarPoint").click());
    expect(container.querySelector(".remote-pick-banner")).toBeNull();
    expect(await tapBar(4)).toEqual({ action: "click", x: 0.8, y: 0.2 });
    await act(async () => button(container, "remote.settings").click());
    await act(async () =>
      [...container.querySelectorAll(".remote-black-bar-point-list li")]
        .find((item) => item.textContent?.includes("Game One"))!
        .querySelector("button")!
        .click(),
    );
    expect(listed()).toEqual(["Game Two"]);
    expect(stored().blackBarPoints).toEqual({ "game-2": { x: 0.1, y: 0.1, title: "Game Two" } });
    await act(async () => button(container, "remote.closeSettings").click());
    expect(await tapBar(5)).toEqual({ action: "click", x: 0, y: 0.5 });
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("routes black-bar mouse right-clicks and wheel input only when enabled", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    let box = { left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 };
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => box },
    });
    const wheel = (x: number, y: number, deltaY: number) => {
      const event = new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: x, clientY: y, deltaY });
      video.dispatchEvent(event);
      return event;
    };
    const option = [...container.querySelectorAll("label")]
      .find((label) => label.textContent === "remote.blackBarClick")!
      .querySelector<HTMLInputElement>("input")!;
    await act(async () => option.click());
    let disabledWheel!: WheelEvent;
    await act(async () => {
      pointer(video, "pointerdown", 1, 10, 50, "mouse", 2);
      pointer(video, "pointerup", 1, 10, 50, "mouse", 2);
      disabledWheel = wheel(10, 50, 1);
    });
    expect(disabledWheel.defaultPrevented).toBe(false);
    expect(sendInput).not.toHaveBeenCalled();
    await act(async () => option.click());
    let horizontalWheel!: WheelEvent;
    let verticalWheel!: WheelEvent;
    let outsideWheel!: WheelEvent;
    await act(async () => {
      pointer(video, "pointerdown", 2, 10, 50, "mouse", 2);
      pointer(video, "pointerup", 2, 10, 50, "mouse", 2);
      horizontalWheel = wheel(190, 50, 1);
      box = { left: 0, top: 0, right: 100, bottom: 200, width: 100, height: 200 };
      verticalWheel = wheel(50, 10, -1);
      outsideWheel = wheel(-1, 10, 1);
    });
    expect(horizontalWheel.defaultPrevented).toBe(true);
    expect(verticalWheel.defaultPrevented).toBe(true);
    expect(outsideWheel.defaultPrevented).toBe(false);
    expect(sendInput.mock.calls.map(([value]) => value)).toEqual([
      { action: "right", x: 0.5, y: 0.5 },
      { action: "scroll", x: 0.5, y: 0.5, delta: -120 },
      { action: "scroll", x: 0.5, y: 0.5, delta: 120 },
    ]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("independently reverses wheel and swipe scrolling in the video and black bars", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 }) },
    });
    const option = (key: string) =>
      [...container.querySelectorAll("label")]
        .find((label) => label.textContent === key)!
        .querySelector<HTMLInputElement>("input")!;
    // Wheel input sent to the game must not scroll the page as well.
    const requestFrame = vi.spyOn(window, "requestAnimationFrame");
    await act(async () => option("remote.fixedWheelScroll").click());
    const wheelOption = option("remote.reverseWheel");
    const swipeOption = option("remote.reverseSwipe");
    expect(wheelOption.checked).toBe(false);
    expect(swipeOption.checked).toBe(false);

    for (const [reverseWheel, reverseSwipe] of [
      [false, false],
      [true, false],
      [true, true],
      [false, true],
    ]) {
      if (wheelOption.checked !== reverseWheel) await act(async () => wheelOption.click());
      if (swipeOption.checked !== reverseSwipe) await act(async () => swipeOption.click());
      sendInput.mockClear();
      await act(async () => {
        for (const x of [75, 10]) {
          video.dispatchEvent(
            new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: x, clientY: 50, deltaY: 1 }),
          );
          video.dispatchEvent(
            new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: x, clientY: 50, deltaY: -1 }),
          );
          pointer(video, "pointerdown", 1, x, 25);
          pointer(video, "pointermove", 1, x, 65);
          pointer(video, "pointermove", 1, x, 25);
          pointer(video, "pointerup", 1, x, 25);
        }
      });
      const wheelDown = reverseWheel ? 120 : -120;
      const swipeDown = reverseSwipe ? -120 : 120;
      expect(sendInput.mock.calls.map(([input]) => input)).toEqual([
        { action: "scroll", x: 0.25, y: 0.5, delta: wheelDown },
        { action: "scroll", x: 0.25, y: 0.5, delta: -wheelDown },
        { action: "scroll", x: 0.25, y: 0.65, delta: swipeDown },
        { action: "scroll", x: 0.25, y: 0.25, delta: -swipeDown },
        { action: "scroll", x: 0.5, y: 0.5, delta: wheelDown },
        { action: "scroll", x: 0.5, y: 0.5, delta: -wheelDown },
        { action: "scroll", x: 0.5, y: 0.5, delta: swipeDown },
        { action: "scroll", x: 0.5, y: 0.5, delta: -swipeDown },
      ]);
    }
    expect(requestFrame).not.toHaveBeenCalled();
    requestFrame.mockRestore();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["remote.closeGame", "/api/game/exit/close", "remote.gameCloseRequested"],
  ["remote.forceExitGame", "/api/game/exit/terminate", "remote.gameTerminated"],
])("confirms game exit before %s", async (choice, path, notice) => {
  const fetchMock = vi.fn(async (url: string) => {
    if (url === "/api/game/exit/prepare")
      return { ok: true, status: 200, json: async () => ({ targetId: "target-1", title: "Test game" }) };
    return successResponse();
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.exitGame").click());
    expect(container.querySelector("dialog[open]")).not.toBeNull();
    expect(fetchMock.mock.calls.filter(([url]) => url === path)).toHaveLength(0);
    await act(async () => button(container, "remote.cancelExitGame").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(fetchMock.mock.calls.filter(([url]) => url === path)).toHaveLength(0);
    await act(async () => button(container, "remote.exitGame").click());
    await act(async () => button(container, choice).click());
    const calls = fetchMock.mock.calls.filter(([url]) => url === path);
    expect(calls).toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledWith(path, expect.objectContaining({ body: '{"targetId":"target-1"}' }));
    expect(container.textContent).toContain(notice);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("drops the game close request notice once the stream ends because the window closed", async () => {
  vi.useFakeTimers();
  let streaming = false;
  let ended = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/session") return successResponse(streaming, ended ? "window_closed" : null);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: false }],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/game/exit/prepare")
        return { ok: true, status: 200, json: async () => ({ targetId: "target-1", title: "Test game" }) };
      if (path === "/api/stream/start") streaming = true;
      return { ok: true, status: 200, json: async () => ({}) };
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => (container.querySelector(".remote-game-cover") as HTMLButtonElement).click());
    await act(async () => button(container, "remote.exitGame").click());
    await act(async () => button(container, "remote.closeGame").click());
    expect(container.textContent).toContain("remote.gameCloseRequested");
    streaming = false;
    ended = true;
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    expect(container.textContent).toContain("remote.windowClosed");
    expect(container.textContent).not.toContain("remote.gameCloseRequested");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports a changed game exit target without retrying", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      if (url === "/api/game/exit/prepare")
        return { ok: true, status: 200, json: async () => ({ targetId: "old-target", title: "Test game" }) };
      if (url === "/api/game/exit/terminate")
        return { ok: false, status: 409, json: async () => ({ error: "game_target_changed" }) };
      return successResponse();
    }),
  );
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.exitGame").click());
    await act(async () => button(container, "remote.forceExitGame").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.gameErrors.game_target_changed");
    expect(container.querySelector("dialog")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("sends mouse hover only when enabled and controlling the video", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, right: 200, bottom: 100, width: 200, height: 100 }) },
    });
    const option = [...container.querySelectorAll("label")]
      .find((label) => label.textContent === "remote.mouseHover")!
      .querySelector<HTMLInputElement>("input")!;
    expect(option.checked).toBe(true);
    await act(async () => {
      pointer(video, "pointermove", 1, 100, 50, "mouse");
    });
    expect(sendInput).toHaveBeenCalledWith({ action: "move", x: 0.5, y: 0.5 }, 0);
    await act(async () => option.click());
    await act(async () => {
      pointer(video, "pointermove", 1, 100, 50, "mouse");
    });
    expect(sendInput).toHaveBeenCalledTimes(1);
    await act(async () => option.click());
    await act(async () => {
      pointer(video, "pointermove", 1, 10, 50, "mouse");
      pointer(video, "pointermove", 1, 100, 50, "touch");
      pointer(video, "pointermove", 1, 100, 50, "mouse", 0, 1);
      pointer(video, "pointermove", 1, 75, 25, "mouse");
    });
    expect(sendInput.mock.calls.map(([input]) => input)).toEqual([
      { action: "move", x: 0.5, y: 0.5 },
      { action: "move", x: 0.25, y: 0.25 },
    ]);
    await act(async () => {
      callbacks.onInputState(false);
    });
    await act(async () => {
      pointer(video, "pointermove", 1, 100, 50, "mouse");
    });
    await act(async () => {
      callbacks.onInputState(true);
      option.click();
    });
    await act(async () => {
      pointer(video, "pointermove", 1, 100, 50, "mouse");
    });
    expect(sendInput).toHaveBeenCalledTimes(2);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("disables the fullscreen button on iOS while connected", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    const fullscreen = button(container, "remote.fullscreen");
    expect(fullscreen.disabled).toBe(false);
    expect(fullscreen.getAttribute("aria-disabled")).toBe("true");
    await act(async () => fullscreen.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.fullscreenUseExpand");
    expect(button(container, "remote.expand").disabled).toBe(false);
    expect(container.querySelector(".remote-stream-hints")?.textContent).toContain(
      "remote.controlsGuide.fullscreenUnsupported",
    );
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("supports fullscreen and exits without reconnecting", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  let fullscreen: Element | null = null;
  Object.defineProperty(document, "fullscreenElement", { configurable: true, get: () => fullscreen });
  Object.defineProperty(document, "exitFullscreen", {
    configurable: true,
    value: vi.fn(async () => {
      fullscreen = null;
      document.dispatchEvent(new Event("fullscreenchange"));
    }),
  });
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    const video = container.querySelector("video")!;
    const media = video.srcObject;
    const display = video.closest(".remote-display")!;
    Object.defineProperty(display, "requestFullscreen", {
      value: vi.fn(async () => {
        fullscreen = display;
        document.dispatchEvent(new Event("fullscreenchange"));
      }),
    });
    await act(async () => button(container, "remote.fullscreen").click());
    expect(fullscreen).toBe(display);
    expect(container.querySelector("[inert]")).not.toBeNull();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(fullscreen).toBeNull();
    expect(container.querySelector("[inert]")).toBeNull();
    expect(video.srcObject).toBe(media);
    expect(mocks.connect).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    delete (document as { fullscreenElement?: Element | null }).fullscreenElement;
    delete (document as { exitFullscreen?: () => Promise<void> }).exitFullscreen;
    container.remove();
  }
});

it("reports when fullscreen is unavailable and restores an expanded view after disconnect", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onConnectionState("connected");
    });
    await act(async () => button(container, "remote.fullscreen").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.fullscreenUnavailable");
    await act(async () => button(container, "remote.expand").click());
    expect(container.querySelector(".remote-display.expanded")).not.toBeNull();
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    expect(container.querySelector(".remote-display.expanded")).toBeNull();
    expect(container.querySelector("[inert]")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports a rejected fullscreen request and supports middle-button hold to exit expanded view", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    const video = container.querySelector("video")!;
    Object.defineProperty(video, "setPointerCapture", { value: vi.fn() });
    Object.defineProperty(video.closest(".remote-display")!, "requestFullscreen", {
      value: vi.fn().mockRejectedValue(new Error("denied")),
    });
    await act(async () => button(container, "remote.fullscreen").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.fullscreenError");
    await act(async () => button(container, "remote.expand").click());
    await act(async () => {
      pointer(video, "pointerdown", 1, 50, 50, "mouse", 1);
      await vi.advanceTimersByTimeAsync(600);
      pointer(video, "pointerup", 1, 50, 50, "mouse", 1);
    });
    expect(container.querySelector(".remote-display.expanded")).toBeNull();
    expect(container.querySelector("[inert]")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  [undefined, "video", 600, false],
  ["expanded", "video", 599, false],
  ["expanded", "video", 600, true],
  ["expanded", "bar", 600, true],
] as const)(
  "opens the %s display on a middle-button hold on the %s for %sms (expands: %s)",
  async (mode, place, duration, expands) => {
    vi.useFakeTimers();
    if (mode) localStorage.setItem("primula.remote.settings", JSON.stringify({ middleHoldDisplay: mode }));
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse(true)));
    vi.stubGlobal("MediaStream", FakeMediaStream);
    const sendInput = vi.fn();
    mocks.connect.mockReturnValue({ sendInput, close: vi.fn() });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.openStream").click());
      const video = container.querySelector("video")!;
      Object.defineProperty(video, "setPointerCapture", { value: vi.fn() });
      const target = place === "video" ? video : container.querySelector<HTMLElement>(".remote-stream-bar")!;
      await act(async () => {
        pointer(target, "pointerdown", 1, 50, 50, "mouse", 1, 4);
        await vi.advanceTimersByTimeAsync(duration);
        pointer(target, "pointerup", 1, 50, 50, "mouse", 1);
        await vi.advanceTimersByTimeAsync(600);
      });
      expect(video.closest(".remote-display")?.classList.contains("expanded")).toBe(expands);
      expect(sendInput).not.toHaveBeenCalled();
      expect(container.textContent?.includes("remote.controlsGuide.displayEnterMiddle")).toBe(mode !== undefined);
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("cancels a middle-button hold that moves before it opens the display", async () => {
  vi.useFakeTimers();
  localStorage.setItem("primula.remote.settings", JSON.stringify({ middleHoldDisplay: "expanded" }));
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse(true)));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.openStream").click());
    const bar = container.querySelector<HTMLElement>(".remote-stream-bar")!;
    await act(async () => {
      pointer(bar, "pointerdown", 1, 50, 50, "mouse", 1, 4);
      pointer(bar, "pointermove", 1, 70, 50, "mouse", -1, 4);
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(container.querySelector(".remote-display.expanded")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("exits fullscreen if a pending request completes after disconnect", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  let fullscreen: Element | null = null;
  let finishRequest!: () => void;
  Object.defineProperty(document, "fullscreenElement", { configurable: true, get: () => fullscreen });
  Object.defineProperty(document, "exitFullscreen", {
    configurable: true,
    value: vi.fn(async () => {
      fullscreen = null;
      document.dispatchEvent(new Event("fullscreenchange"));
    }),
  });
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    const display = container.querySelector(".remote-display")!;
    Object.defineProperty(display, "requestFullscreen", {
      value: () =>
        new Promise<void>((resolve) => {
          finishRequest = () => {
            fullscreen = display;
            document.dispatchEvent(new Event("fullscreenchange"));
            resolve();
          };
        }),
    });
    await act(async () => button(container, "remote.fullscreen").click());
    await act(async () => {
      callbacks.onConnectionState("closed");
    });
    await act(async () => finishRequest());
    expect(fullscreen).toBeNull();
    expect(container.querySelector("[inert]")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    delete (document as { fullscreenElement?: Element | null }).fullscreenElement;
    delete (document as { exitFullscreen?: () => Promise<void> }).exitFullscreen;
    container.remove();
  }
});

it("registers a device, connects and sends only valid single-pointer taps", async () => {
  const fetchMock = vi.fn(async (path: string) =>
    path === "/api/session" ? { ok: false, status: 401 } : successResponse(),
  );
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  const close = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close };
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    const [name, pin] = container.querySelectorAll("input");
    await act(async () => {
      change(name, "Phone");
      change(pin, "123456");
    });
    await act(async () => {
      container.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/pair",
      expect.objectContaining({
        body: '{"pin":"123456","name":"Phone"}',
      }),
    );
    await act(async () => {
      button(container, "remote.connect").click();
    });
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 1600 },
      videoHeight: { value: 900 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, right: 400, bottom: 400, width: 400, height: 400 }) },
    });
    await act(async () => {
      pointer(video, "pointerdown", 1, 200, 200);
      pointer(video, "pointerup", 1, 200, 200);
      pointer(video, "pointerdown", 2, 200, 10);
      pointer(video, "pointerup", 2, 200, 10);
      pointer(video, "pointerdown", 3, 200, 200);
      pointer(video, "pointermove", 3, 230, 200);
      pointer(video, "pointerup", 3, 200, 200);
      pointer(video, "pointerdown", 4, 200, 200);
      pointer(video, "pointerdown", 5, 210, 200);
      pointer(video, "pointerup", 4, 200, 200);
      pointer(video, "pointerup", 5, 210, 200);
    });
    expect(sendInput.mock.calls.map(([input]) => input)).toEqual([
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.5 },
      { action: "down", x: 0.5, y: 0.5 },
      { action: "up" },
    ]);
    let rejectPlay!: (reason: Error) => void;
    Object.defineProperty(video, "play", {
      value: vi.fn(
        () =>
          new Promise<void>((_, reject) => {
            rejectPlay = reject;
          }),
      ),
    });
    await act(async () => {
      callbacks.onTrack({} as MediaStreamTrack);
    });
    await act(async () => {
      button(container, "remote.disconnect").click();
    });
    await act(async () => {
      rejectPlay(new Error("Playback aborted"));
    });
    expect(close).toHaveBeenCalledOnce();
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("surfaces registration errors and permits retry", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValueOnce({ ok: false, status: 503 }).mockResolvedValueOnce({ ok: false, status: 401 }),
  );
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.sessionError");
    await act(async () => {
      button(container, "remote.retry").click();
    });
    expect(container.querySelector("form")).not.toBeNull();
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("releases an active drag on focus loss or input rejection", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi.fn();
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close: vi.fn() };
  });

  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => {
      button(container, "remote.connect").click();
    });
    await act(async () => {
      callbacks.onConnectionState("connected");
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, width: 100, height: 100 }) },
    });
    await act(async () => {
      pointer(video, "pointerdown", 1, 50, 50);
      pointer(video, "pointerdown", 2, 60, 50);
      window.dispatchEvent(new Event("blur"));
      pointer(video, "pointerup", 1, 50, 50);
      pointer(video, "pointerup", 2, 60, 50);
      pointer(video, "pointerdown", 3, 50, 50);
      pointer(video, "pointerdown", 4, 60, 50);
      callbacks.onInputResult({ ok: false, error: "Not focused" });
      pointer(video, "pointerup", 3, 50, 50);
      pointer(video, "pointerup", 4, 60, 50);
    });
    expect(sendInput.mock.calls.map(([input]) => input.action)).toEqual(["down", "up", "down", "up"]);
    const alert = container.querySelector('[role="alert"]')!;
    expect(alert.textContent).toContain("Not focused");
    expect(alert.compareDocumentPosition(video) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(video.nextElementSibling).toBeNull();
    const wheel = new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: 50, clientY: 50, deltaY: 1 });
    await act(async () => {
      video.dispatchEvent(wheel);
    });
    expect(wheel.defaultPrevented).toBe(true);
    expect(sendInput).toHaveBeenLastCalledWith({ action: "scroll", x: 0.5, y: 0.5, delta: -120 }, 0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("closes the connection if sending input fails during a drag", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let callbacks!: RemoteConnectionEvents;
  const sendInput = vi
    .fn()
    .mockImplementationOnce(() => {})
    .mockImplementationOnce(() => {
      throw new Error("Input channel is congested");
    });
  const close = vi.fn(() => {
    callbacks.onInputState(false);
    callbacks.onConnectionState("closed");
  });
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput, close };
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => {
      button(container, "remote.connect").click();
    });
    await act(async () => {
      callbacks.onInputState(true);
    });
    const video = container.querySelector("video")!;
    Object.defineProperties(video, {
      videoWidth: { value: 100 },
      videoHeight: { value: 100 },
      setPointerCapture: { value: vi.fn() },
      getBoundingClientRect: { value: () => ({ left: 0, top: 0, width: 100, height: 100 }) },
    });
    await act(async () => {
      pointer(video, "pointerdown", 1, 50, 50, "mouse");
      pointer(video, "pointermove", 1, 60, 50, "mouse");
      pointer(video, "pointerup", 1, 60, 50, "mouse");
    });
    expect(close).toHaveBeenCalledOnce();
    expect(sendInput).toHaveBeenCalledTimes(2);
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Input channel is congested");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("allows pairing without presenting unavailable streaming controls", async () => {
  let paired = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path === "/api/pair") paired = true;
      return path === "/api/session" && !paired ? { ok: false, status: 401 } : successResponse(false);
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    const [name, pin] = container.querySelectorAll("input");
    await act(async () => {
      change(name, "Phone");
      change(pin, "123456");
    });
    await act(async () => {
      container.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(container.textContent).not.toContain("remote.pairingOnly");
    expect(container.querySelector('[aria-label="remote.openStream"]')).toBeNull();
    expect(container.querySelector(".remote-games")).not.toBeNull();
    expect(container.querySelector("video")).toBeNull();
    expect(mocks.connect).not.toHaveBeenCalled();
    await act(async () => {
      button(container, "remote.reconnect").click();
    });
    expect(container.textContent).not.toContain("remote.pairingOnly");
    expect(container.querySelector('[aria-label="remote.openStream"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("rejects a session response without stream availability", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: true, status: 200, json: async () => ({}) }));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.sessionError");
    expect(mocks.connect).not.toHaveBeenCalled();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("updates stream availability and disconnects when streaming stops or registration is revoked", async () => {
  vi.useFakeTimers();
  let sessionCalls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path !== "/api/session") return successResponse(false);
      sessionCalls++;
      if (sessionCalls === 4) return { ok: false, status: 401 };
      return successResponse(sessionCalls === 2);
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const close = vi.fn();
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.textContent).not.toContain("remote.pairingOnly");
    expect(container.querySelector('[aria-label="remote.openStream"]')).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(button(container, "remote.openStream").closest(".remote-header-actions")?.firstElementChild).toBe(
      button(container, "remote.openStream"),
    );
    expect(button(container, "remote.connect")).not.toBeNull();
    await act(async () => {
      button(container, "remote.connect").click();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(close).toHaveBeenCalledOnce();
    expect(container.querySelector("video")).toBeNull();
    expect(container.querySelector('[aria-label="remote.openStream"]')).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(container.querySelector("form")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it.each([
  ["window_closed", false, "remote.windowClosed"],
  ["stopped", false, "remote.streamStopped"],
  ["stopped", true, "remote.streamIdle"],
] as const)(
  "reports %s (idle: %s) as a normal end even when signalling fails first",
  async (endReason, idle, notice) => {
    vi.useFakeTimers();
    let closed = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => (closed ? successResponse(false, endReason, idle) : successResponse())),
    );
    vi.stubGlobal("MediaStream", FakeMediaStream);
    let callbacks!: RemoteConnectionEvents;
    mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput: vi.fn(), close: vi.fn() };
    });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => button(container, "remote.connect").click());
      await act(async () => {
        callbacks.onConnectionState("closed");
        callbacks.onError(new Error("Signalling connection failed"));
      });
      expect(container.querySelector('[role="alert"]')).toBeNull();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(3200);
      });
      expect(container.querySelector('[role="alert"]')).toBeNull();
      closed = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      expect(container.textContent).toContain(notice);
      expect(container.querySelector('[role="alert"]')).toBeNull();
      expect(container.querySelector("video")).toBeNull();
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("retains a connection error when the stream failed rather than the game window closing", async () => {
  let failed = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => (failed ? successResponse(false, "failed") : successResponse())),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    failed = true;
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      "remote.connectionError: Signalling connection failed",
    );
    expect(container.textContent).not.toContain("remote.windowClosed");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports a signalling error if the stream remains available", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(successResponse()));
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  mocks.connect.mockImplementation((events: RemoteConnectionEvents) => {
    callbacks = events;
    return { sendInput: vi.fn(), close: vi.fn() };
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      "remote.connectionError: Signalling connection failed",
    );
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("does not apply an old end status to a new connection", async () => {
  let finish!: (value: ReturnType<typeof successResponse>) => void;
  const pending = new Promise<ReturnType<typeof successResponse>>((resolve) => {
    finish = resolve;
  });
  let sessionCalls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn((path: string) => {
      if (path !== "/api/session") return Promise.resolve(successResponse());
      sessionCalls++;
      return sessionCalls === 1 ? Promise.resolve(successResponse()) : pending;
    }),
  );
  vi.stubGlobal("MediaStream", FakeMediaStream);
  let callbacks!: RemoteConnectionEvents;
  const newClose = vi.fn();
  mocks.connect
    .mockImplementationOnce((events: RemoteConnectionEvents) => {
      callbacks = events;
      return { sendInput: vi.fn(), close: vi.fn() };
    })
    .mockReturnValueOnce({ sendInput: vi.fn(), close: newClose });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      callbacks.onConnectionState("closed");
      callbacks.onError(new Error("Signalling connection failed"));
    });
    await act(async () => button(container, "remote.connect").click());
    await act(async () => {
      finish(successResponse(false, "window_closed"));
    });
    expect(newClose).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain("remote.windowClosed");
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports and retries a failed background session refresh", async () => {
  vi.useFakeTimers();
  let sessionCalls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path !== "/api/session") return successResponse(false);
      sessionCalls++;
      if (sessionCalls === 2) throw new Error("network");
      return successResponse(sessionCalls > 2);
    }),
  );
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("remote.sessionError");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(button(container, "remote.connect")).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it.each([true, false])(
  "shows the Sandboxie support reminder and launches again once it is continued or closed: %s",
  async (continuedHere) => {
    vi.useFakeTimers();
    let reminderOpen = false;
    let launches = 0;
    let available = false;
    const fetchMock = vi.fn(async (path: string) => {
      if (path === "/api/session") return successResponse(available);
      if (path === "/api/games")
        return {
          ok: true,
          status: 200,
          json: async () => ({
            games: [{ gameId: "game-1", title: "Test game", running: false }],
            more: false,
            streamGameId: null,
          }),
        };
      if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
      if (path === "/api/games/launch") {
        launches++;
        if (launches === 1) {
          reminderOpen = true;
          return { ok: false, status: 409, json: async () => ({ error: "sandboxie_reminder" }) };
        }
      }
      if (path === "/api/sandboxie/reminder")
        return {
          ok: true,
          status: 200,
          json: async () =>
            reminderOpen
              ? { open: true, image: "data:image/png;base64,AAAA", message: "Reminder text", continuable: true }
              : { open: false },
        };
      if (path === "/api/sandboxie/reminder/continue") reminderOpen = false;
      if (path === "/api/stream/start") available = true;
      return { ok: true, status: 200, json: async () => ({}) };
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("MediaStream", FakeMediaStream);
    mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    try {
      await act(async () => root.render(<RemoteApp />));
      await act(async () => gameCover(container).click());
      expect(container.textContent).toContain("remote.sandboxieReminder");
      const image = container.querySelector<HTMLImageElement>(".remote-sandboxie-reminder-image");
      expect(image?.src).toBe("data:image/png;base64,AAAA");
      expect(image?.alt).toBe("Reminder text");
      expect(launches).toBe(1);
      if (continuedHere) {
        await act(async () => button(container, "remote.sandboxieReminderContinue").click());
        await act(async () => {
          await vi.advanceTimersByTimeAsync(0);
        });
        expect(fetchMock.mock.calls.some(([path]) => path === "/api/sandboxie/reminder/continue")).toBe(true);
      } else {
        reminderOpen = false;
        await act(async () => {
          await vi.advanceTimersByTimeAsync(1000);
        });
        expect(fetchMock.mock.calls.some(([path]) => path === "/api/sandboxie/reminder/continue")).toBe(false);
      }
      expect(launches).toBe(2);
      expect(container.querySelector(".remote-sandboxie-reminder-image")).toBeNull();
      expect(mocks.connect).toHaveBeenCalledOnce();
    } finally {
      await act(async () => root.unmount());
      container.remove();
    }
  },
);

it("lists the games of other PCs after this PC's, and names the PCs that do not answer", async () => {
  const requests: object[] = [];
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === "/api/session") return successResponse(false);
    if (path === "/api/games") {
      const body = JSON.parse(String(init?.body)) as { offset: number; source?: string };
      requests.push(body);
      const page =
        body.source === undefined
          ? {
              games: [{ gameId: "game-1", title: "Local", running: false, pc: { name: "pc-a" } }],
              more: true,
              streamGameId: null,
              nextSource: "pc-b-id",
            }
          : body.source === "pc-b-id"
            ? {
                games: [
                  {
                    gameId: "peer:pc-b-id:game-2",
                    title: "Remote",
                    running: true,
                    pc: { name: "pc-b" },
                  },
                ],
                more: true,
                streamGameId: null,
                nextSource: "pc-c-id",
              }
            : {
                games: [],
                more: false,
                streamGameId: null,
                sourceError: { name: "pc-c", error: "peer_unreachable" },
              };
      return { ok: true, status: 200, json: async () => page };
    }
    return successResponse(false);
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(requests).toEqual([{ offset: 0 }, { offset: 0, source: "pc-b-id" }, { offset: 0, source: "pc-c-id" }]);
    expect(container.textContent).toContain("Local");
    expect(container.textContent).toContain("Remote");
    // Each game names its PC, with the running one first.
    expect(
      [...container.querySelectorAll(".remote-game-pc")].map((pc) => [
        pc.closest(".remote-game-card")?.querySelector(".remote-game-title")?.textContent,
        pc.textContent,
      ]),
    ).toEqual([
      ["Remote", "pc-b"],
      ["Local", "pc-a"],
    ]);
    expect(container.textContent).toContain("remote.pcsUnavailable");
    // A game on another PC is launched and exited through this PC like its own.
    expect(container.querySelectorAll("button.remote-game-cover")).toHaveLength(2);
    expect(container.querySelector(".remote-game-terminate")?.getAttribute("aria-label")).toBe(
      "remote.terminateGameNamed",
    );
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("filters the games by PC, also while searching and while the chosen PC does not answer", async () => {
  let peerAnswers = true;
  const own = { gameId: "game-1", title: "Local", running: false };
  let hub = true;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      if (path !== "/api/games") return successResponse(false);
      const { source } = JSON.parse(String(init?.body)) as { source?: string };
      const page = !hub
        ? { games: [own], more: false, streamGameId: null }
        : source === undefined
          ? { games: [{ ...own, pc: { name: "pc-a" } }], more: true, streamGameId: null, nextSource: "pc-b-id" }
          : peerAnswers
            ? {
                games: [{ gameId: "peer:pc-b-id:game-2", title: "Remote", running: false, pc: { name: "pc-b" } }],
                more: false,
                streamGameId: null,
              }
            : {
                games: [],
                more: false,
                streamGameId: null,
                sourceError: { name: "pc-b", error: "peer_unreachable" },
              };
      return { ok: true, status: 200, json: async () => page };
    }),
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const titles = () => [...container.querySelectorAll(".remote-game-title")].map((title) => title.textContent);
  const filter = () => container.querySelector<HTMLSelectElement>(".remote-pc-filter select");
  const choose = (name: string) =>
    act(async () => {
      filter()!.value = name;
      filter()!.dispatchEvent(new Event("change", { bubbles: true }));
    });
  const search = (text: string) =>
    act(async () => {
      const input = container.querySelector<HTMLInputElement>(".remote-search input")!;
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, text);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  const refresh = () =>
    act(async () => container.querySelector<HTMLButtonElement>('[aria-label="remote.refreshGames"]')!.click());
  try {
    await act(async () => root.render(<RemoteApp />));
    expect([...filter()!.options].map((option) => option.value)).toEqual(["", "pc-a", "pc-b"]);
    expect(titles()).toHaveLength(2);
    await choose("pc-b");
    expect(titles()).toEqual(["Remote"]);

    await search("Local");
    expect(titles()).toEqual([]);
    expect(container.textContent).toContain("remote.searchNoResults");
    await choose("");
    expect(titles()).toEqual(["Local"]);
    await search("");

    await choose("pc-b");
    peerAnswers = false;
    await refresh();
    expect(filter()!.value).toBe("pc-b");
    expect(titles()).toEqual([]);
    peerAnswers = true;
    await refresh();
    expect(titles()).toEqual(["Remote"]);

    // Without other PCs there is nothing to filter by.
    hub = false;
    await refresh();
    expect(filter()).toBeNull();
    expect(titles()).toEqual(["Local"]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows games while another PC is slow to answer, and asks again until that PC answers", async () => {
  vi.useFakeTimers();
  const json = (value: object) => ({ ok: true, status: 200, json: async () => value });
  const failed = {
    games: [],
    more: false,
    streamGameId: null,
    sourceError: { name: "pc-b", error: "peer_unreachable" },
  };
  let answer: (() => void) | undefined;
  let peerRequests = 0;
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path !== "/api/games") return successResponse(false);
    const body = JSON.parse(String(init?.body)) as { source?: string };
    if (body.source === undefined) {
      return json({
        games: [{ gameId: "game-1", title: "Local", running: false }],
        more: true,
        streamGameId: null,
        nextSource: "pc-b-id",
      });
    }
    peerRequests++;
    if (peerRequests === 1) await new Promise<void>((resolve) => (answer = resolve));
    if (peerRequests < 3) return json(failed);
    return json({
      games: [{ gameId: "peer:pc-b-id:game-2", title: "Remote", running: false, pc: { name: "pc-b" } }],
      more: false,
      streamGameId: null,
    });
  });
  vi.stubGlobal("fetch", fetchMock);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const advance = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  try {
    await act(async () => root.render(<RemoteApp />));
    expect(container.textContent).toContain("Local");
    expect(container.textContent).toContain("remote.gamesLoading");

    await act(async () => answer?.());
    expect(container.textContent).not.toContain("remote.gamesLoading");
    expect(container.textContent).toContain("remote.pcsUnavailable");

    // The PC is still starting at the first retry, and answers the second.
    await advance(15_000);
    expect(peerRequests).toBe(2);
    expect(container.textContent).toContain("Local");
    expect(container.textContent).toContain("remote.pcsUnavailable");
    await advance(15_000);
    expect(peerRequests).toBe(3);
    expect(container.textContent).toContain("Remote");
    expect(container.textContent).not.toContain("remote.pcsUnavailable");

    await advance(60_000);
    expect(peerRequests).toBe(3);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("pairs with the ticket from Primula and starts the game it asked for", async () => {
  vi.useFakeTimers();
  let paired = false;
  let available = false;
  const bodies = new Map<string, unknown>();
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    bodies.set(path, JSON.parse(String(init?.body ?? "{}")));
    if (path === "/api/session") return paired ? successResponse(available) : { ok: false, status: 401 };
    if (path === "/api/pair") {
      paired = true;
      return successResponse(false);
    }
    if (path === "/api/games/status")
      return {
        ok: true,
        status: 200,
        json: async () => ({ runningGameIds: [], uncertainGameIds: [], incomplete: false, streamGameId: null }),
      };
    if (path === "/api/stream/prepare") return { ok: true, status: 200, json: async () => ({ status: "inactive" }) };
    if (path === "/api/stream/start") available = true;
    return successResponse(false);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  mocks.connect.mockReturnValue({ sendInput: vi.fn(), close: vi.fn() });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(<RemoteApp launch={{ ticket: "ticket-1", name: "PC", gameId: "peer:pc-b:game-1" }} />),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(bodies.get("/api/pair")).toEqual({ ticket: "ticket-1", name: "PC" });
    expect(bodies.get("/api/games/launch")).toEqual({ gameId: "peer:pc-b:game-1" });
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/pair")).toHaveLength(1);
    expect(mocks.connect).toHaveBeenCalledOnce();
    // Opened as part of Primula, it shows the stream only: no list, and no way back to one.
    expect(fetchMock.mock.calls.some(([path]) => path === "/api/games")).toBe(false);
    expect(container.querySelector('input[type="search"]')).toBeNull();
    expect(container.querySelector('[aria-label="remote.backToGames"]')).toBeNull();
    expect(sessionStorage.getItem("primula-remote-stream-only")).toBe("1");

    // Primula opens another game in the same window by changing only the fragment.
    window.history.replaceState(null, "", "/#ticket=ticket-2&name=PC&game=peer%3Apc-b%3Agame-2");
    await act(async () => {
      window.dispatchEvent(new HashChangeEvent("hashchange"));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(window.location.hash).toBe("");
    expect(bodies.get("/api/games/launch")).toEqual({ gameId: "peer:pc-b:game-2" });
    expect(fetchMock.mock.calls.filter(([path]) => path === "/api/pair")).toHaveLength(1);
    expect(mocks.connect).toHaveBeenCalledTimes(2);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
