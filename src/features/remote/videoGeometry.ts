import type { Position } from "./remoteInput";
import type { BlackBarTarget } from "./deviceSettings";

// Rounding can put the pointer just outside the image at its very edge, where a click would be dropped.
const EDGE_TOLERANCE = 0.001;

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
  if (!point) return null;
  const x = Math.min(Math.max(point.x, 0), 1);
  const y = Math.min(Math.max(point.y, 0), 1);
  return Math.abs(point.x - x) <= EDGE_TOLERANCE && Math.abs(point.y - y) <= EDGE_TOLERANCE ? { x, y } : null;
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

const INFO_GAP = 4;

type Size = { width: number; height: number };
export type InfoPlacement = Position & { stacked: boolean };

/**
 * Where the top left corner of information of the given size goes within the video element: the left or top black bar
 * when it has room, or else the top left of the game when overGame is set. Null hides it.
 */
function infoPosition(
  video: HTMLVideoElement,
  size: Size,
  safeArea: { top: number; left: number },
  overGame: boolean,
): Position | null {
  const box = video.getBoundingClientRect();
  if (!video.videoWidth || !video.videoHeight || !box.width || !box.height) return null;
  const scale = Math.min(box.width / video.videoWidth, box.height / video.videoHeight);
  const barWidth = (box.width - video.videoWidth * scale) / 2;
  const barHeight = (box.height - video.videoHeight * scale) / 2;
  if (barWidth >= size.width + INFO_GAP * 2) {
    // A landscape phone's camera cutout is halfway down the bar, so the bar is usable above it. Its left inset is about
    // the size of the screen's rounded corner, which they stay below.
    return { x: (barWidth - size.width) / 2, y: Math.max(safeArea.top, safeArea.left) + INFO_GAP };
  }
  if (barHeight - safeArea.top >= size.height + INFO_GAP * 2) {
    // Next to the game, away from the status bar and the camera cutout.
    return { x: safeArea.left + INFO_GAP, y: barHeight - size.height - INFO_GAP };
  }
  if (!overGame) return null;
  return { x: Math.max(barWidth, safeArea.left) + INFO_GAP, y: Math.max(barHeight, safeArea.top) + INFO_GAP };
}

/**
 * Where the clock and playtime go and whether they are stacked, which is done only to fit in a black bar with no room for
 * them side by side. Null hides them.
 */
export function infoPlacement(
  video: HTMLVideoElement,
  row: Size,
  stack: Size,
  safeArea: { top: number; left: number },
  overGame: boolean,
): InfoPlacement | null {
  const inRow = infoPosition(video, row, safeArea, false);
  if (inRow) return { ...inRow, stacked: false };
  const inStack = infoPosition(video, stack, safeArea, false);
  if (inStack) return { ...inStack, stacked: true };
  const overlaid = overGame ? infoPosition(video, row, safeArea, true) : null;
  return overlaid && { ...overlaid, stacked: false };
}
