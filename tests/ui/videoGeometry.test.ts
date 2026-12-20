import { describe, expect, it } from "vitest";
import { videoPosition } from "../../src/features/remote/videoGeometry";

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
