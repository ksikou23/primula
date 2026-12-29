import { describe, expect, it } from "vitest";
import { clockPosition, videoPosition } from "../../src/features/remote/videoGeometry";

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

describe("clock position", () => {
  const clock = { width: 50, height: 20 };
  const noInset = { top: 0, left: 0 };

  it("uses the left black bar, below the rounded corner of a phone", () => {
    const element = video(850, 390, 1600, 900);
    expect(clockPosition(element, clock, { top: 0, left: 59 }, false)).toEqual({
      x: expect.closeTo(14.17, 1),
      y: 63,
    });
  });

  it("uses the top black bar next to the game", () => {
    expect(clockPosition(video(400, 800, 1600, 900), clock, { top: 59, left: 0 }, false)).toEqual({ x: 4, y: 263.5 });
  });

  it("goes over the game only when allowed if no black bar has room", () => {
    const element = video(840, 450, 1600, 900);
    expect(clockPosition(element, clock, noInset, false)).toBeNull();
    expect(clockPosition(element, clock, noInset, true)).toEqual({ x: 24, y: 4 });
  });

  it("does not count the part of the top bar under the status bar", () => {
    const element = video(800, 510, 1600, 900);
    expect(clockPosition(element, clock, noInset, false)).toEqual({ x: 4, y: 6 });
    expect(clockPosition(element, clock, { top: 24, left: 0 }, false)).toBeNull();
  });

  it("stays hidden until the video has a size", () => {
    expect(clockPosition(video(800, 450, 0, 0), clock, noInset, true)).toBeNull();
  });
});
