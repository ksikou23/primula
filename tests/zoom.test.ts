import assert from "node:assert/strict";
import test from "node:test";
import { MAX_SCALE, UNZOOMED, clampView, pan, pinch, zoomAt } from "../src/lib/zoom.ts";

const size = { width: 1000, height: 600 };

test("keeps the image covering the stage and within the zoom limits", () => {
  assert.deepEqual(clampView({ scale: 0.5, x: 50, y: -10 }, size), UNZOOMED);
  assert.deepEqual(clampView({ scale: 2, x: 100, y: -900 }, size), { scale: 2, x: 0, y: -600 });
  assert.equal(clampView({ scale: 9, x: 0, y: 0 }, size).scale, MAX_SCALE);
});

test("zooms in on the tapped point", () => {
  const view = zoomAt(UNZOOMED, { x: 600, y: 300 }, 2, size);
  assert.deepEqual(view, { scale: 2, x: -600, y: -300 });
  // The point stays under the finger.
  assert.equal((600 - view.x) / view.scale, 600);
  assert.deepEqual(zoomAt(view, { x: 600, y: 300 }, 1, size), UNZOOMED);
});

test("stays on the pointed point when zooming past the limit", () => {
  const point = { x: 500, y: 300 };
  const full = zoomAt(UNZOOMED, point, MAX_SCALE, size);
  assert.deepEqual(zoomAt(full, point, MAX_SCALE * 1.2, size), full);
});

test("pinches around the fingers and follows them as they move", () => {
  const middle = { x: 500, y: 300 };
  const zoomed = pinch(UNZOOMED, middle, 100, middle, 200, size);
  assert.deepEqual(zoomed, { scale: 2, x: -500, y: -300 });
  // Moving both fingers moves the image with them.
  const moved = pinch(UNZOOMED, middle, 100, { x: 450, y: 280 }, 200, size);
  assert.deepEqual(moved, { scale: 2, x: -550, y: -320 });
  // Pinching in stops at the whole image.
  assert.deepEqual(pinch(zoomed, middle, 200, middle, 50, size), UNZOOMED);
});

test("drags a zoomed image without leaving an edge", () => {
  const view = { scale: 2, x: -500, y: -300 };
  assert.deepEqual(pan(view, { x: 100, y: 100 }, { x: 150, y: 80 }, size), { scale: 2, x: -450, y: -320 });
  assert.deepEqual(pan(view, { x: 100, y: 100 }, { x: 900, y: 100 }, size), { scale: 2, x: 0, y: -300 });
  assert.deepEqual(pan(UNZOOMED, { x: 0, y: 0 }, { x: 100, y: 0 }, size), UNZOOMED);
});
