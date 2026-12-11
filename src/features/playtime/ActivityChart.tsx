import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent,
  type ReactNode,
} from "react";
import { ZoomIn, ZoomOut } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  activityRanges,
  activityTicks,
  centeredScrollLeft,
  formatMinute,
  resizedScrollLeft,
  visibleAxisRange,
  type ActivityRange,
} from "./activity";
import { useGameTitle } from "../games/useGameTitle";
import { formatPlaytime, type PlaytimeSettings } from "./playtime";
import type { DailyActivity } from "./PlaytimeHistory";

type Tooltip = { range: ActivityRange; x: number; y: number };

export function ActivityChart({
  date,
  activities,
  settings,
  toolbarContent,
  children,
  preserveCenterOnResize = false,
  showGameTitles = true,
}: {
  date: string;
  activities: DailyActivity[] | null;
  settings: PlaytimeSettings | null;
  toolbarContent?: ReactNode;
  children?: ReactNode;
  preserveCenterOnResize?: boolean;
  showGameTitles?: boolean;
}) {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  const [zoom, setZoom] = useState(1);
  const [tooltip, setTooltip] = useState<Tooltip | null>(null);
  const [viewport, setViewport] = useState<{ left: number; width: number; axisWidth: number } | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const axisRef = useRef<HTMLDivElement>(null);
  const viewportRef = useRef<{ left: number; width: number; axisWidth: number } | null>(null);
  const zoomCenterRef = useRef<number | null>(null);
  const rows = useMemo(
    () =>
      (activities ?? []).map((activity) => ({
        ...activity,
        ranges: activityRanges(activity.activityMinutes),
      })),
    [activities],
  );
  const hasChart = activities !== null && settings !== null;
  const ticks = activityTicks(zoom);
  const visibleRange = viewport && visibleAxisRange(viewport.left, viewport.width, viewport.axisWidth);

  const updateViewport = useCallback(() => {
    const scroll = scrollRef.current;
    const axis = axisRef.current;
    if (!scroll || !axis) return;
    const width = scroll.clientWidth;
    const axisWidth = axis.getBoundingClientRect().width;
    if (!width || !axisWidth) return;
    const previous = viewportRef.current;
    if (preserveCenterOnResize && previous && previous.width !== width) {
      scroll.scrollLeft = resizedScrollLeft(previous, width, axisWidth);
    }
    const next = { left: scroll.scrollLeft, width, axisWidth };
    viewportRef.current = next;
    setViewport((current) =>
      current && current.left === next.left && current.width === next.width && current.axisWidth === next.axisWidth
        ? current
        : next,
    );
  }, [preserveCenterOnResize]);

  useLayoutEffect(() => {
    setZoom(1);
    setTooltip(null);
    setViewport(null);
    viewportRef.current = null;
    zoomCenterRef.current = null;
  }, [date, hasChart]);

  useLayoutEffect(() => {
    const scroll = scrollRef.current;
    const axis = axisRef.current;
    if (!scroll || !axis) return;
    if (zoomCenterRef.current !== null) {
      scroll.scrollLeft = centeredScrollLeft(
        zoomCenterRef.current,
        scroll.clientWidth,
        axis.getBoundingClientRect().width,
      );
      zoomCenterRef.current = null;
    }
    updateViewport();
    const observer = new ResizeObserver(updateViewport);
    observer.observe(scroll);
    observer.observe(axis);
    return () => observer.disconnect();
  }, [date, hasChart, zoom, updateViewport]);

  useEffect(() => {
    const scroll = scrollRef.current;
    if (!scroll) return;
    const onWheel = (event: WheelEvent) => {
      if (
        event.defaultPrevented ||
        !event.cancelable ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.shiftKey ||
        event.deltaX !== 0
      )
        return;
      const scale =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE
          ? 16
          : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
            ? scroll.clientWidth
            : 1;
      const delta = event.deltaY * scale;
      const max = scroll.scrollWidth - scroll.clientWidth;
      if ((delta > 0 && scroll.scrollLeft < max) || (delta < 0 && scroll.scrollLeft > 0)) {
        event.preventDefault();
        scroll.scrollLeft += delta;
      }
    };
    scroll.addEventListener("wheel", onWheel, { passive: false });
    return () => scroll.removeEventListener("wheel", onWheel);
  }, [date, hasChart]);

  function changeZoom(factor: number) {
    const scroll = scrollRef.current;
    const axisWidth = axisRef.current?.getBoundingClientRect().width;
    if (!scroll || !axisWidth) {
      console.error("Cannot change zoom without a visible activity chart.");
      return;
    }
    const range = visibleAxisRange(scroll.scrollLeft, scroll.clientWidth, axisWidth);
    zoomCenterRef.current = (range.left + range.right) / 2 / axisWidth;
    setTooltip(null);
    setZoom((value) => value * factor);
  }

  function showTooltip(event: PointerEvent<SVGSVGElement>, ranges: ActivityRange[]) {
    const rect = event.currentTarget.getBoundingClientRect();
    const minute = Math.floor(((event.clientX - rect.left) / rect.width) * 1440);
    const range = ranges.find((item) => minute >= item.start && minute < item.end);
    setTooltip(range ? { range, x: event.clientX, y: event.clientY } : null);
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className={`flex items-center gap-2 ${hasChart ? "" : "invisible"}`}>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={zoom === 1}
            aria-label={t("history.zoomOut")}
            onClick={() => changeZoom(0.5)}
          >
            <ZoomOut aria-hidden="true" />
          </Button>
          <span className="w-8 text-center text-sm tabular-nums" aria-live="polite">
            {zoom}×
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={zoom === 16}
            aria-label={t("history.zoomIn")}
            onClick={() => changeZoom(2)}
          >
            <ZoomIn aria-hidden="true" />
          </Button>
        </div>
        {toolbarContent && <div className="ml-6 flex items-center gap-2">{toolbarContent}</div>}
      </div>
      {hasChart ? (
        <div
          ref={scrollRef}
          className="overflow-x-auto"
          role="region"
          aria-label={t("history.chart")}
          tabIndex={0}
          onScroll={() => {
            setTooltip(null);
            updateViewport();
          }}
        >
          <div style={{ width: `${zoom * 100}%` }}>
            <div ref={axisRef} className="relative h-6 text-xs text-muted-foreground tabular-nums">
              {ticks.map((minute) => {
                const position = viewport ? (minute / 1440) * viewport.axisWidth : 0;
                const visible = visibleRange && position >= visibleRange.left && position <= visibleRange.right;
                return (
                  <span
                    key={minute}
                    className="absolute whitespace-nowrap"
                    style={{
                      left: `${(minute / 1440) * 100}%`,
                      visibility: visible ? "visible" : "hidden",
                      transform: visibleRange
                        ? `translateX(clamp(${visibleRange.left - position}px, -50%, calc(${visibleRange.right - position}px - 100%)))`
                        : undefined,
                    }}
                  >
                    {formatMinute(minute)}
                  </span>
                );
              })}
            </div>
            {rows.map((row) => (
              <div key={row.gameId} className="mb-4">
                <div
                  className="sticky left-0 flex w-fit max-w-full flex-col text-sm"
                  style={{ maxWidth: viewport ? `${viewport.width}px` : "100%" }}
                >
                  {showGameTitles && (
                    <span
                      className="min-w-0 truncate font-medium"
                      title={gameTitle(row.gameId, row.title) ?? t("games.unknownTitle")}
                    >
                      {gameTitle(row.gameId, row.title) ?? t("games.unknownTitle")}
                    </span>
                  )}
                  <span className="text-muted-foreground">
                    {t("history.dailyTotal", {
                      time: formatPlaytime(row.playtimeSeconds, settings, t),
                    })}
                  </span>
                </div>
                <svg
                  className="mt-1 block h-7 w-full rounded-sm ring-1 ring-border"
                  viewBox="0 0 1440 28"
                  preserveAspectRatio="none"
                  role="img"
                  aria-label={t("history.chartFor", {
                    title: gameTitle(row.gameId, row.title) ?? t("games.unknownTitle"),
                  })}
                  onPointerMove={(event) => showTooltip(event, row.ranges)}
                  onPointerLeave={() => setTooltip(null)}
                >
                  <rect width="1440" height="28" rx="2" className="fill-muted" />
                  {row.ranges.map((range) => (
                    <rect
                      key={range.start}
                      x={range.start}
                      width={range.end - range.start}
                      height="28"
                      className="fill-primary"
                    />
                  ))}
                </svg>
                <ul className="sr-only" aria-label={t("history.recordedRanges")}>
                  {row.ranges.map((range) => (
                    <li key={range.start}>
                      {formatMinute(range.start)}–{formatMinute(range.end)}
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        </div>
      ) : (
        children
      )}
      {hasChart && tooltip && (
        <div
          role="tooltip"
          className="pointer-events-none fixed z-50 rounded-md bg-foreground px-3 py-1.5 text-xs text-background shadow-md"
          style={{
            left: Math.max(0, Math.min(tooltip.x + 12, window.innerWidth - 180)),
            top: Math.max(0, tooltip.y - 36),
          }}
        >
          {t("history.recordedRange", {
            start: formatMinute(tooltip.range.start),
            end: formatMinute(tooltip.range.end),
          })}
        </div>
      )}
    </div>
  );
}
