import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { infoPlacement, type InfoPlacement } from "./videoGeometry";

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

/**
 * Playtime with units, so that it is not taken for a time of day. It is rounded like the playtime in Primula, and
 * leaves out the minutes of long times to fit in a narrow black bar.
 */
export function formatInfoPlaytime(seconds: number): string {
  const minutes = Math.floor((seconds + 30) / 60);
  const hours = Math.floor(minutes / 60);
  if (hours === 0) return `${minutes}m`;
  if (hours >= 100) return `${hours}h`;
  return `${hours}h${String(minutes % 60).padStart(2, "0")}m`;
}

/** The time and the playtime, without those that are null. */
export function InfoText({ time, playtime }: { time: string | null; playtime: string | null }) {
  return (
    <>
      {time !== null && <time>{time}</time>}
      {playtime !== null && <span className="remote-info-playtime">{playtime}</span>}
    </>
  );
}

/** This device's time and the playtime above the video, while the stream is part of the page. */
export function OutsideInfo({ showClock, playtime }: { showClock: boolean; playtime: string | null }) {
  const time = useCurrentTime();
  return (
    <div className="remote-info-outside">
      <InfoText time={showClock ? time : null} playtime={playtime} />
    </div>
  );
}

/** The font size of the clock and playtime shown at a percentage of its normal size. */
export function infoFontSize(percent: number): string {
  return `${(0.9 * percent) / 100}rem`;
}

/**
 * This device's time and the playtime in a black bar of the stream, or over the game when no bar has room and overGame is
 * set. At least one of them must be given.
 */
export function StreamInfo({
  video,
  overGame,
  size,
  showClock,
  playtime,
}: {
  video: RefObject<HTMLVideoElement | null>;
  overGame: boolean;
  /** The percentage of the normal size to show them at. */
  size: number;
  showClock: boolean;
  playtime: string | null;
}) {
  const layer = useRef<HTMLDivElement>(null);
  const info = useRef<HTMLDivElement>(null);
  const time = useCurrentTime();
  const [placement, setPlacement] = useState<InfoPlacement | null>(null);

  useLayoutEffect(() => {
    const element = video.current;
    const label = info.current;
    if (!element || !layer.current || !label) return;
    // The layer's padding is the safe area, which scripts cannot read directly.
    const safeArea = getComputedStyle(layer.current);
    const style = getComputedStyle(label);
    const pixels = (value: string) => parseFloat(value) || 0;
    // Measured each time, since the stream is not laid out while the settings are open.
    const place = () => {
      // The parts keep their sizes however they are arranged, so both arrangements are known from either.
      const parts = [...label.children] as HTMLElement[];
      const widths = parts.map((part) => part.offsetWidth);
      const heights = parts.map((part) => part.offsetHeight);
      const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);
      const paddingX = pixels(style.paddingLeft) + pixels(style.paddingRight);
      const paddingY = pixels(style.paddingTop) + pixels(style.paddingBottom);
      setPlacement(
        infoPlacement(
          element,
          {
            width: sum(widths) + pixels(style.columnGap) * (parts.length - 1) + paddingX,
            height: Math.max(...heights) + paddingY,
          },
          { width: Math.max(...widths) + paddingX, height: sum(heights) + paddingY },
          { top: pixels(safeArea.paddingTop), left: pixels(safeArea.paddingLeft) },
          overGame,
        ),
      );
    };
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
    <div ref={layer} className="remote-info-layer">
      <div
        ref={info}
        className={placement?.stacked ? "remote-info remote-info-stacked" : "remote-info"}
        style={{
          fontSize: infoFontSize(size),
          ...(placement ? { left: placement.x, top: placement.y } : { visibility: "hidden" }),
        }}
      >
        <InfoText time={showClock ? time : null} playtime={playtime} />
      </div>
    </div>
  );
}
