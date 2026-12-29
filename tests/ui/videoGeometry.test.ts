import { describe, expect, it } from "vitest";
import { formatInfoPlaytime } from "../../src/features/remote/StreamInfo";
import { infoPlacement, videoPosition } from "../../src/features/remote/videoGeometry";

function video(width: number, height: number, videoWidth: number, videoHeight: number) {
  const box = { left: 0, top: 0, right: width, bottom: height, width, height };
  return { videoWidth, videoHeight, getBoundingClientRect: () => box } as unknown as HTMLVideoElement;
}

describe("video position", () => {
  it("accepts the very edge of the image when rounding puts it just outside", () => {
    const element = video(1024, 768, 1916, 1078);
    expect(videoPosition(element, 0, 384)).toEqual({ x: 0, y: 0.5 });
    expect(videoPosition(element, 1024, 384)).toEqual({ x: 1, y: 0.5 });
  });

  it("rejects points on a black bar", () => {
    const element = video(1024, 768, 1916, 1078);
    expect(videoPosition(element, 512, 0)).toBeNull();
    expect(videoPosition(element, 512, 90)).toBeNull();
  });
});

describe("clock placement", () => {
  const clock = { width: 50, height: 20 };
  const noInset = { top: 0, left: 0 };

  it("uses the left black bar, below the rounded corner of a phone", () => {
    const element = video(850, 390, 1600, 900);
    expect(infoPlacement(element, clock, clock, { top: 0, left: 59 }, false)).toEqual({
      x: expect.closeTo(14.17, 1),
      y: 63,
      stacked: false,
    });
  });

  it("uses the top black bar next to the game", () => {
    expect(infoPlacement(video(400, 800, 1600, 900), clock, clock, { top: 59, left: 0 }, false)).toEqual({
      x: 4,
      y: 263.5,
      stacked: false,
    });
  });

  it("goes over the game only when allowed if no black bar has room", () => {
    const element = video(840, 450, 1600, 900);
    expect(infoPlacement(element, clock, clock, noInset, false)).toBeNull();
    expect(infoPlacement(element, clock, clock, noInset, true)).toEqual({ x: 24, y: 4, stacked: false });
  });

  it("does not count the part of the top bar under the status bar", () => {
    const element = video(800, 510, 1600, 900);
    expect(infoPlacement(element, clock, clock, noInset, false)).toEqual({ x: 4, y: 6, stacked: false });
    expect(infoPlacement(element, clock, clock, { top: 24, left: 0 }, false)).toBeNull();
  });

  it("stacks the parts only to fit in a black bar", () => {
    const row = { width: 110, height: 20 };
    const stack = { width: 50, height: 36 };
    expect(infoPlacement(video(1100, 450, 1600, 900), row, stack, noInset, true)).toEqual({
      x: 20,
      y: 4,
      stacked: false,
    });
    expect(infoPlacement(video(960, 450, 1600, 900), row, stack, noInset, true)).toEqual({
      x: 15,
      y: 4,
      stacked: true,
    });
    expect(infoPlacement(video(800, 450, 1600, 900), row, stack, noInset, true)).toEqual({
      x: 4,
      y: 4,
      stacked: false,
    });
  });

  it("stays hidden until the video has a size", () => {
    expect(infoPlacement(video(800, 450, 0, 0), clock, clock, noInset, true)).toBeNull();
  });
});

describe("clock playtime", () => {
  it("shows units and leaves out what a narrow bar has no room for", () => {
    expect(formatInfoPlaytime(0)).toBe("0m");
    expect(formatInfoPlaytime(23 * 60)).toBe("23m");
    expect(formatInfoPlaytime(3_600 + 5 * 60)).toBe("1h05m");
    // Rounded to the nearest minute, like the playtime in Primula.
    expect(formatInfoPlaytime(3_599)).toBe("1h00m");
    expect(formatInfoPlaytime(123 * 3_600 + 45 * 60)).toBe("123h");
  });
});
