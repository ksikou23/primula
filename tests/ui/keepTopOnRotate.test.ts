// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useKeepTopOnRotate } from "../../src/features/remote/useKeepTopOnRotate";

let scrollY = 0;
const scrollTo = vi.fn((_x: number, y: number) => {
  scrollY = y;
});

function scroll(y: number) {
  scrollY = y;
  window.dispatchEvent(new Event("scroll"));
}

let root: Root | undefined;

function render() {
  function Probe() {
    useKeepTopOnRotate();
    return null;
  }
  root = createRoot(document.createElement("div"));
  act(() => root?.render(createElement(Probe)));
}

function rotate(width: number) {
  window.innerWidth = width;
  window.dispatchEvent(new Event("resize"));
}

describe("useKeepTopOnRotate", () => {
  beforeEach(() => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    vi.useFakeTimers();
    scrollY = 0;
    window.innerWidth = 844;
    vi.spyOn(window, "scrollY", "get").mockImplementation(() => scrollY);
    vi.spyOn(window, "scrollTo").mockImplementation(scrollTo as never);
  });

  afterEach(() => {
    act(() => root?.unmount());
    vi.useRealTimers();
    vi.restoreAllMocks();
    scrollTo.mockClear();
  });

  it("returns to the top when rotating scrolls a page that was at the top", () => {
    render();
    rotate(390);
    scroll(47);
    expect(scrollY).toBe(0);
  });

  it("returns to the top when the scroll comes before the resize", () => {
    render();
    window.innerWidth = 390;
    scroll(47);
    expect(scrollY).toBe(0);
  });

  it("keeps the position when the page was scrolled down", () => {
    render();
    scroll(300);
    rotate(390);
    scroll(320);
    expect(scrollTo).not.toHaveBeenCalled();
    expect(scrollY).toBe(320);
  });

  it("lets the page scroll once the rotation has settled", () => {
    render();
    rotate(390);
    vi.advanceTimersByTime(600);
    scroll(200);
    expect(scrollTo).not.toHaveBeenCalled();
    expect(scrollY).toBe(200);
  });
});
