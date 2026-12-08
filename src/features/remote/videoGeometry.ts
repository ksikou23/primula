import type { Position } from "./remoteInput";
import type { BlackBarTarget } from "./deviceSettings";

// Maps a client point to coordinates relative to the shown image, which may fall outside 0 to 1 on a black bar.
function imagePoint(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  image?: HTMLImageElement | null,
): Position | null {
  const box = video.getBoundingClientRect();
  const sourceWidth = image ? image.naturalWidth : video.videoWidth;
  const sourceHeight = image ? image.naturalHeight : video.videoHeight;
  if (!sourceWidth || !sourceHeight || !box.width || !box.height) return null;
  const scale = Math.min(box.width / sourceWidth, box.height / sourceHeight);
  const width = sourceWidth * scale;
  const height = sourceHeight * scale;
  return {
    x: (clientX - box.left - (box.width - width) / 2) / width,
    y: (clientY - box.top - (box.height - height) / 2) / height,
  };
}

export function videoPosition(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  image?: HTMLImageElement | null,
): Position | null {
  const point = imagePoint(video, clientX, clientY, image);
  return point && point.x >= 0 && point.x <= 1 && point.y >= 0 && point.y <= 1 ? point : null;
}

export function blackBarPosition(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  target: BlackBarTarget,
  savedPoint: Position | null,
  image?: HTMLImageElement | null,
): Position | null {
  const box = video.getBoundingClientRect();
  const point = imagePoint(video, clientX, clientY, image);
  if (!point || clientX < box.left || clientX > box.right || clientY < box.top || clientY > box.bottom) return null;
  if (savedPoint) return savedPoint;
  if (target === "center") return { x: 0.5, y: 0.5 };
  return { x: Math.min(Math.max(point.x, 0), 1), y: Math.min(Math.max(point.y, 0), 1) };
}
