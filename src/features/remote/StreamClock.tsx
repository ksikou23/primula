import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { clockPosition } from "./videoGeometry";
import type { Position } from "./remoteInput";

function currentTime(): string {
  const now = new Date();
  return `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
}

function useCurrentTime(): string {
  const [time, setTime] = useState(currentTime);
  useEffect(() => {
    // Checked every second rather than once a minute, so the time is right soon after the device wakes up.
    const timer = window.setInterval(() => setTime(currentTime()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return time;
}

/** This device's time above the video, while the stream is part of the page. */
export function OutsideClock() {
  return <time className="remote-clock-outside">{useCurrentTime()}</time>;
}

/** The font size of a clock shown at a percentage of its normal size. */
export function clockFontSize(percent: number): string {
  return `${(0.9 * percent) / 100}rem`;
}

/** This device's time in a black bar of the stream, or over the game when no bar has room and overGame is set. */
export function StreamClock({
  video,
  overGame,
  size,
}: {
  video: RefObject<HTMLVideoElement | null>;
  overGame: boolean;
  /** The percentage of the normal size to show the clock at. */
  size: number;
}) {
  const layer = useRef<HTMLDivElement>(null);
  const clock = useRef<HTMLTimeElement>(null);
  const time = useCurrentTime();
  const [position, setPosition] = useState<Position | null>(null);

  useLayoutEffect(() => {
    const element = video.current;
    const label = clock.current;
    if (!element || !layer.current || !label) return;
    // The layer's padding is the safe area, which scripts cannot read directly.
    const safeArea = getComputedStyle(layer.current);
    // Measured each time, since the stream is not laid out while the settings are open.
    const place = () =>
      setPosition(
        clockPosition(
          element,
          { width: label.offsetWidth, height: label.offsetHeight },
          { top: parseFloat(safeArea.paddingTop) || 0, left: parseFloat(safeArea.paddingLeft) || 0 },
          overGame,
        ),
      );
    place();
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(place);
    observer?.observe(element);
    observer?.observe(label);
    // The game's own size can change during the stream.
    element.addEventListener("resize", place);
    // The safe area can change without the video changing its size.
    const timer = window.setInterval(place, 1000);
    return () => {
      observer?.disconnect();
      element.removeEventListener("resize", place);
      window.clearInterval(timer);
    };
  }, [video, overGame]);

  return (
    <div ref={layer} className="remote-clock-layer">
      <time
        ref={clock}
        className="remote-clock"
        style={{
          fontSize: clockFontSize(size),
          ...(position ? { left: position.x, top: position.y } : { visibility: "hidden" }),
        }}
      >
        {time}
      </time>
    </div>
  );
}
