// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hideWhileLaunchStretched } from "../../src/features/remote/launchStretch";

let now = 0;
let frames: FrameRequestCallback[] = [];

function size(inner: [number, number], outer: [number, number]) {
  Object.assign(window, { innerWidth: inner[0], innerHeight: inner[1], outerWidth: outer[0], outerHeight: outer[1] });
}

function nextFrame(ms = 16) {
  now += ms;
  const pending = frames;
  frames = [];
  for (const callback of pending) callback(now);
}

describe("hideWhileLaunchStretched", () => {
  let element: HTMLElement;

  beforeEach(() => {
    now = 0;
    frames = [];
    element = document.createElement("div");
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPad)");
    Object.assign(navigator, { standalone: true });
    vi.spyOn(performance, "now").mockImplementation(() => now);
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    Reflect.deleteProperty(navigator, "standalone");
  });

  it("hides the page until the window takes the landscape shape of the page", () => {
    size([1376, 1000], [1032, 1376]);
    hideWhileLaunchStretched(element);
    expect(element.style.visibility).toBe("hidden");

    nextFrame();
    expect(element.style.visibility).toBe("hidden");

    size([1376, 1000], [1376, 1032]);
    nextFrame();
    expect(element.style.visibility).toBe("");
    expect(frames).toHaveLength(0);
  });

  it("shows the page after a while even if the window keeps its shape", () => {
    size([1376, 1000], [1032, 1376]);
    hideWhileLaunchStretched(element);
    nextFrame(500);
    expect(element.style.visibility).toBe("hidden");
    nextFrame(500);
    expect(element.style.visibility).toBe("");
  });

  it("leaves the page alone when the window already has the shape of the page", () => {
    size([1376, 1000], [1376, 1032]);
    hideWhileLaunchStretched(element);
    expect(element.style.visibility).toBe("");
    expect(frames).toHaveLength(0);
  });

  it("leaves the page alone outside a Home Screen app", () => {
    Reflect.deleteProperty(navigator, "standalone");
    size([1376, 1000], [1032, 1376]);
    hideWhileLaunchStretched(element);
    expect(element.style.visibility).toBe("");
  });
});
