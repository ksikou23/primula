/**
 * Zooming into a screenshot. The image's layer is scaled from its top left corner and moved by
 * `x` and `y`, which keep it covering the stage it is shown on.
 */
export type ZoomView = { scale: number; x: number; y: number };
export type Point = { x: number; y: number };
export type Size = { width: number; height: number };

export const MAX_SCALE = 5;
/** How far a double tap zooms in. */
export const TAP_SCALE = 2.5;
export const UNZOOMED: ZoomView = { scale: 1, x: 0, y: 0 };

export function clampView(view: ZoomView, size: Size): ZoomView {
  const scale = Math.min(Math.max(view.scale, 1), MAX_SCALE);
  const clamp = (value: number, length: number) => Math.min(Math.max(value, length * (1 - scale)), 0);
  return { scale, x: clamp(view.x, size.width), y: clamp(view.y, size.height) };
}

/** The view at `scale` that keeps what is under `point` there. */
export function zoomAt(view: ZoomView, point: Point, wanted: number, size: Size): ZoomView {
  // Limited first, as a position worked out for a scale past the limit would move the image once the scale is cut.
  const scale = Math.min(Math.max(wanted, 1), MAX_SCALE);
  const contentX = (point.x - view.x) / view.scale;
  const contentY = (point.y - view.y) / view.scale;
  return clampView({ scale, x: point.x - scale * contentX, y: point.y - scale * contentY }, size);
}

/**
 * The view while two fingers pinch: what was between them at the start stays between them, scaled by how far apart
 * they have moved.
 */
export function pinch(
  start: ZoomView,
  startMiddle: Point,
  startDistance: number,
  middle: Point,
  distance: number,
  size: Size,
): ZoomView {
  const scale = Math.min(Math.max((start.scale * distance) / Math.max(startDistance, 1), 1), MAX_SCALE);
  const contentX = (startMiddle.x - start.x) / start.scale;
  const contentY = (startMiddle.y - start.y) / start.scale;
  return clampView({ scale, x: middle.x - scale * contentX, y: middle.y - scale * contentY }, size);
}

/** The view while one finger drags a zoomed image. */
export function pan(start: ZoomView, from: Point, to: Point, size: Size): ZoomView {
  return clampView({ scale: start.scale, x: start.x + to.x - from.x, y: start.y + to.y - from.y }, size);
}
