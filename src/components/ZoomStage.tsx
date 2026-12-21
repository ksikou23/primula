import { useEffect, useRef, useState, type PointerEvent, type ReactNode, type WheelEvent } from "react";
import { TAP_SCALE, UNZOOMED, pan, pinch, zoomAt, type Point, type Size, type ZoomView } from "../lib/zoom";

const DOUBLE_TAP_MS = 300;
/** How far a finger may move before a tap becomes a drag. */
const TAP_SLOP = 10;
/** How far a finger must move sideways to show the next image while the image is not zoomed. */
const SWIPE_DISTANCE = 50;
/**
 * How steep a swipe may be, as its vertical move over its sideways one. A thumb often swipes at a slant, and a vertical
 * move means nothing here, so swipes up to about 56 degrees count.
 */
const SWIPE_SLOPE = 1.5;

function middleOf(a: Point, b: Point): Point {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
}

function distanceOf(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

/**
 * An image, zoomed with two fingers, the wheel or a double tap and dragged while zoomed, or swiped to the next one
 * while not. The browser's own zoom is kept out, as it zooms the whole page from its corner, where the image cannot be
 * reached. `children` are shown over the image until it is zoomed. They are hidden rather than removed then: a finger
 * that went down on one would otherwise never be seen to lift, and would turn the next drag into a pinch.
 */
export function ZoomStage({
  className,
  zoomClassName,
  image,
  alt,
  placeholder,
  onSwipe,
  children,
}: {
  /** The stage, which sizes itself; `data-zoomed` is set on it while the image is zoomed. */
  className: string;
  /** The layer over the whole stage that is moved and scaled, centering the image. */
  zoomClassName: string;
  image: string | null;
  alt: string;
  placeholder: ReactNode;
  /** A swipe of the whole image: 1 toward the left, -1 toward the right. */
  onSwipe: (step: number) => void;
  children: ReactNode;
}) {
  const stage = useRef<HTMLDivElement>(null);
  const swipeStart = useRef<Point | null>(null);
  const [view, setView] = useState(UNZOOMED);
  const current = useRef(view);
  const pointers = useRef(new Map<number, Point>());
  const gesture = useRef<{ view: ZoomView; points: Point[] }>({ view: UNZOOMED, points: [] });
  const moved = useRef(false);
  const lastTap = useRef<{ time: number; point: Point } | null>(null);
  // A drag or pinch that ends on a side's button is not a press of it.
  const swallowClick = useRef(false);
  // A finger's tap on a side waits to see whether a second tap makes it a double tap.
  const pendingSide = useRef<number | null>(null);

  function cancelSide() {
    if (pendingSide.current !== null) window.clearTimeout(pendingSide.current);
    pendingSide.current = null;
  }

  useEffect(() => cancelSide, []);

  function apply(next: ZoomView) {
    current.current = next;
    setView(next);
  }

  function stageSize(): Size {
    const rect = stage.current?.getBoundingClientRect();
    return { width: rect?.width ?? 0, height: rect?.height ?? 0 };
  }

  function pointOf(event: { clientX: number; clientY: number }): Point {
    const rect = stage.current?.getBoundingClientRect();
    return { x: event.clientX - (rect?.left ?? 0), y: event.clientY - (rect?.top ?? 0) };
  }

  // Each change of fingers starts the gesture again from where the image is.
  function restart() {
    gesture.current = { view: current.current, points: [...pointers.current.values()] };
  }

  function down(event: PointerEvent<HTMLDivElement>) {
    // The first finger starts a new touch, so any finger still recorded was lifted unseen.
    if (event.isPrimary) pointers.current.clear();
    cancelSide();
    if (pointers.current.size === 0) {
      moved.current = false;
      swallowClick.current = false;
      swipeStart.current = pointOf(event);
    } else {
      // A second finger makes it a pinch.
      swipeStart.current = null;
    }
    pointers.current.set(event.pointerId, pointOf(event));
    restart();
  }

  function moveTo(event: PointerEvent<HTMLDivElement>) {
    if (!pointers.current.has(event.pointerId)) return;
    pointers.current.set(event.pointerId, pointOf(event));
    const start = gesture.current;
    const points = [...pointers.current.values()];
    if (points.length >= 2 && start.points.length >= 2) {
      moved.current = true;
      apply(
        pinch(
          start.view,
          middleOf(start.points[0], start.points[1]),
          distanceOf(start.points[0], start.points[1]),
          middleOf(points[0], points[1]),
          distanceOf(points[0], points[1]),
          stageSize(),
        ),
      );
    } else if (points.length === 1 && start.points.length === 1) {
      if (distanceOf(points[0], start.points[0]) > TAP_SLOP) moved.current = true;
      if (moved.current && start.view.scale > 1) apply(pan(start.view, start.points[0], points[0], stageSize()));
    }
  }

  function up(event: PointerEvent<HTMLDivElement>) {
    if (!pointers.current.delete(event.pointerId)) return;
    restart();
    if (moved.current) swallowClick.current = true;
    if (pointers.current.size > 0 || event.type !== "pointerup") return;
    const point = pointOf(event);
    const from = swipeStart.current;
    if (moved.current) {
      const dx = point.x - (from?.x ?? point.x);
      const dy = point.y - (from?.y ?? point.y);
      if (
        from &&
        current.current.scale === 1 &&
        Math.abs(dx) >= SWIPE_DISTANCE &&
        Math.abs(dy) < SWIPE_SLOPE * Math.abs(dx)
      ) {
        onSwipe(dx < 0 ? 1 : -1);
      }
      return;
    }
    const previous = lastTap.current;
    if (previous && event.timeStamp - previous.time < DOUBLE_TAP_MS && distanceOf(previous.point, point) < 30) {
      lastTap.current = null;
      swallowClick.current = true;
      const view = current.current;
      apply(view.scale > 1 ? UNZOOMED : zoomAt(view, point, TAP_SCALE, stageSize()));
    } else {
      lastTap.current = { time: event.timeStamp, point };
      const side = event.pointerType === "mouse" ? null : (event.target as Element).closest("button");
      if (side) {
        swallowClick.current = true;
        pendingSide.current = window.setTimeout(() => {
          pendingSide.current = null;
          swallowClick.current = false;
          side.click();
        }, DOUBLE_TAP_MS);
      }
    }
  }

  function wheel(event: WheelEvent<HTMLDivElement>) {
    const view = current.current;
    apply(zoomAt(view, pointOf(event), view.scale * (event.deltaY < 0 ? 1.2 : 1 / 1.2), stageSize()));
  }

  return (
    <div
      ref={stage}
      className={className}
      data-zoomed={view.scale > 1 || undefined}
      onPointerDown={down}
      onPointerMove={moveTo}
      onPointerUp={up}
      onPointerCancel={up}
      onWheel={image ? wheel : undefined}
      onClickCapture={(event) => {
        if (!swallowClick.current) return;
        swallowClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      {image ? (
        <div
          className={zoomClassName}
          style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` }}
        >
          <img src={image} alt={alt} draggable={false} />
        </div>
      ) : (
        placeholder
      )}
      {children}
    </div>
  );
}
