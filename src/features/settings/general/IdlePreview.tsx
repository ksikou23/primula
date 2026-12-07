import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { formatIdleTimeout, type IdleHandling } from "@/features/playtime/playtime";

/** The share of the bar given to the time played before the last input. */
const PLAYED_PERCENT = 20;
const STRIPES = "bg-[repeating-linear-gradient(135deg,var(--color-muted-foreground)_0_2px,transparent_2px_6px)]";

function Marker({ percent, label, above = false }: { percent: number; label: string; above?: boolean }) {
  const align = percent >= 100 ? "-translate-x-full text-right" : percent <= 0 ? "" : "-translate-x-1/2 text-center";
  return (
    <span
      className={`absolute ${above ? "bottom-full mb-1" : "top-full mt-1"} whitespace-nowrap text-xs text-muted-foreground ${align}`}
      style={{ left: `${percent}%` }}
    >
      {label}
    </span>
  );
}

function Swatch({ className, label }: { className: string; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span aria-hidden="true" className={`inline-block size-3 rounded-sm ${className}`} />
      {label}
    </span>
  );
}

/** One example: a bar of segments with markers, a legend and what the example means. */
function Example({
  title,
  segments,
  markers,
  legend,
  caption,
  markersAbove,
}: {
  title: string;
  segments: { className: string; width: number }[];
  markers: ReactNode;
  legend: ReactNode;
  caption: string;
  markersAbove: boolean;
}) {
  return (
    <figure className="space-y-2 rounded-lg border border-border p-3">
      <figcaption className="text-sm font-medium">{title}</figcaption>
      <div aria-hidden="true" className={`relative ${markersAbove ? "mt-6" : "mt-2"} mb-6`}>
        <div className="flex h-3 overflow-hidden rounded-full">
          {segments.map((segment, index) => (
            <div key={index} className={segment.className} style={{ width: `${segment.width}%` }} />
          ))}
        </div>
        {markers}
      </div>
      <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">{legend}</div>
      <p className="text-sm text-muted-foreground">{caption}</p>
    </figure>
  );
}

/**
 * Shows with two examples which part of the time counts as playtime with the chosen settings: input
 * that resumes before the user is found idle, and input that stops for twice the idle timeout.
 */
export function IdlePreview({
  timeout,
  grace,
  handling,
  reviewRequired,
}: {
  timeout: number;
  grace: number;
  handling: IdleHandling;
  reviewRequired: boolean;
}) {
  const { t } = useTranslation();
  const idle = timeout * 2;
  const resumedEarly = timeout >= 2 ? Math.floor(timeout / 2) : timeout / 2;
  const duration = (minutes: number) =>
    minutes < 1
      ? t("playtime.idlePreview.seconds", { seconds: Math.round(minutes * 60) })
      : formatIdleTimeout(minutes, t);
  const position = (minutes: number) => PLAYED_PERCENT + ((100 - PLAYED_PERCENT) * minutes) / idle;
  const include = handling === "include";
  const values = { total: duration(idle), grace: duration(grace), excluded: duration(idle - grace) };
  const caption = include
    ? t(reviewRequired ? "playtime.idlePreview.includeReview" : "playtime.idlePreview.include", values)
    : t(grace === 0 ? "playtime.idlePreview.excludeAll" : "playtime.idlePreview.exclude", values) +
      (reviewRequired ? t("playtime.idlePreview.reviewSuffix") : "");
  const detected = (
    <>
      <span className="absolute inset-y-0 w-px bg-foreground" style={{ left: `${position(timeout)}%` }} />
      <Marker percent={position(timeout)} label={t("playtime.idlePreview.detected", { time: duration(timeout) })} />
    </>
  );

  return (
    <div className="space-y-3">
      <Example
        title={t("playtime.idlePreview.activeTitle", { time: duration(resumedEarly) })}
        markersAbove
        segments={[
          { className: "bg-primary", width: PLAYED_PERCENT },
          { className: "bg-primary/55", width: position(resumedEarly) - PLAYED_PERCENT },
          { className: "bg-primary", width: 100 - position(resumedEarly) },
        ]}
        markers={
          <>
            <Marker percent={PLAYED_PERCENT} label={t("playtime.idlePreview.lastInput")} />
            <Marker
              percent={position(resumedEarly)}
              label={t("playtime.idlePreview.input", { time: duration(resumedEarly) })}
              above
            />
            <span
              className="absolute inset-y-0 w-px border-l border-dashed border-foreground"
              style={{ left: `${position(timeout)}%` }}
            />
            <Marker
              percent={position(timeout)}
              label={t("playtime.idlePreview.notDetected", { time: duration(timeout) })}
            />
          </>
        }
        legend={
          <>
            <Swatch className="bg-primary" label={t("playtime.idlePreview.played")} />
            <Swatch className="bg-primary/55" label={t("playtime.idlePreview.addedOnInput")} />
          </>
        }
        caption={t("playtime.idlePreview.active", { time: duration(resumedEarly), timeout: duration(timeout) })}
      />
      <Example
        title={t("playtime.idlePreview.title", { time: duration(idle) })}
        markersAbove={grace > 0}
        segments={[
          { className: "bg-primary", width: PLAYED_PERCENT },
          ...(grace > 0 ? [{ className: "bg-primary/70", width: position(grace) - PLAYED_PERCENT }] : []),
          { className: include ? "bg-primary/35" : `${STRIPES} opacity-40`, width: 100 - position(grace) },
        ]}
        markers={
          <>
            <Marker percent={PLAYED_PERCENT} label={t("playtime.idlePreview.lastInput")} />
            {grace > 0 && <Marker percent={position(grace)} label={`+${duration(grace)}`} above />}
            {detected}
            <Marker percent={100} label={t("playtime.idlePreview.resumed", { time: duration(idle) })} />
          </>
        }
        legend={
          <>
            <Swatch className="bg-primary" label={t("playtime.idlePreview.played")} />
            {grace > 0 && (
              <Swatch
                className="bg-primary/70"
                label={t(include ? "playtime.idlePreview.suggested" : "playtime.idlePreview.kept")}
              />
            )}
            {include ? (
              <Swatch className="bg-primary/35" label={t("playtime.idlePreview.included")} />
            ) : (
              <Swatch className={`${STRIPES} opacity-60`} label={t("playtime.idlePreview.excluded")} />
            )}
          </>
        }
        caption={caption}
      />
    </div>
  );
}
