import { useEffect, useRef, useState } from "react";
import { RotateCcw, Volume2, VolumeX, X } from "lucide-react";
import { useTranslation } from "react-i18next";

export type HostVolume = { percent: number; muted: boolean };
type VolumeChange = { percent?: number; muted?: boolean };
type RemoteRequest = (path: string, body: object) => Promise<unknown>;

const SEND_INTERVAL_MS = 150;
const knownErrors = new Set(["not_viewing", "game_not_running", "volume_unavailable", "unknown_outcome"]);

export function parseHostVolume(value: unknown): HostVolume | null {
  if (!value || typeof value !== "object" || !("volume" in value)) throw new Error("Invalid volume response");
  const volume = value.volume;
  if (volume === null) return null;
  if (
    volume &&
    typeof volume === "object" &&
    "percent" in volume &&
    typeof volume.percent === "number" &&
    "muted" in volume &&
    typeof volume.muted === "boolean"
  ) {
    return { percent: volume.percent, muted: volume.muted };
  }
  throw new Error("Invalid volume response");
}

/** Controls the PC-side volume of the streamed game. Slider changes are sent at most every 150 ms. */
export function HostVolumePanel({ request, onClose }: { request: RemoteRequest; onClose: () => void }) {
  const { t } = useTranslation();
  const [volume, setVolume] = useState<HostVolume | null | undefined>(undefined);
  const [draft, setDraft] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const queued = useRef<VolumeChange | null>(null);
  const sending = useRef(false);
  const lastSent = useRef(0);
  const timer = useRef<number | undefined>(undefined);
  const mounted = useRef(true);
  const requestRef = useRef(request);
  requestRef.current = request;

  function fail(reason: unknown) {
    const code = reason instanceof Error ? reason.message : "";
    if (code === "unauthorized") return;
    console.error("Failed to control the PC volume:", reason);
    setError(knownErrors.has(code) ? code : "default");
  }

  async function load() {
    setError(null);
    try {
      const result = parseHostVolume(await requestRef.current("/api/game/volume", {}));
      if (mounted.current) setVolume(result);
    } catch (reason) {
      if (mounted.current) fail(reason);
    }
  }

  async function send() {
    timer.current = undefined;
    const change = queued.current;
    if (!change || sending.current) return;
    queued.current = null;
    sending.current = true;
    lastSent.current = Date.now();
    try {
      const result = parseHostVolume(
        await requestRef.current("/api/game/volume/set", {
          percent: change.percent ?? null,
          muted: change.muted ?? null,
        }),
      );
      if (!mounted.current) return;
      setError(null);
      setVolume(result);
      if (!queued.current) setDraft((current) => (current === result?.percent ? null : current));
    } catch (reason) {
      if (!mounted.current) return;
      queued.current = null;
      setDraft(null);
      fail(reason);
    } finally {
      sending.current = false;
      if (queued.current) schedule();
    }
  }

  function schedule() {
    if (sending.current || timer.current !== undefined) return;
    const wait = Math.max(0, lastSent.current + SEND_INTERVAL_MS - Date.now());
    timer.current = window.setTimeout(() => void send(), wait);
  }

  function change(next: VolumeChange) {
    queued.current = { ...queued.current, ...next };
    schedule();
  }

  useEffect(() => {
    mounted.current = true;
    void load();
    return () => {
      mounted.current = false;
      window.clearTimeout(timer.current);
      timer.current = undefined;
      // Deliver the last slider position even when the panel closes mid-drag.
      const change = queued.current;
      queued.current = null;
      if (change) {
        requestRef
          .current("/api/game/volume/set", {
            percent: change.percent ?? null,
            muted: change.muted ?? null,
          })
          .catch((reason: unknown) => console.error("Failed to control the PC volume:", reason));
      }
    };
  }, []);

  const available = volume !== undefined && volume !== null;
  const percent = draft ?? volume?.percent ?? 0;
  const muted = volume?.muted ?? false;

  return (
    <section
      className="remote-text-panel remote-volume-panel"
      aria-label={t("remote.hostVolume.title")}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="remote-volume-header">
        <h2>{t("remote.hostVolume.title")}</h2>
        <button
          type="button"
          className="remote-icon-button"
          aria-label={t("remote.hostVolume.close")}
          title={t("remote.hostVolume.close")}
          onClick={onClose}
        >
          <X aria-hidden="true" />
        </button>
      </div>
      <p className="remote-volume-note">{t("remote.hostVolume.description")}</p>
      {volume === null && <p className="remote-volume-note">{t("remote.hostVolume.noAudio")}</p>}
      <div className="remote-volume-row">
        <button
          type="button"
          className={`remote-icon-button${muted ? " remote-stream-active" : ""}`}
          aria-label={t(muted ? "remote.hostVolume.unmute" : "remote.hostVolume.mute")}
          title={t(muted ? "remote.hostVolume.unmute" : "remote.hostVolume.mute")}
          aria-pressed={muted}
          disabled={!available}
          onClick={() => {
            setVolume((current) => (current ? { ...current, muted: !muted } : current));
            change({ muted: !muted });
          }}
        >
          {muted ? <VolumeX aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
        </button>
        <input
          type="range"
          min={0}
          max={100}
          step={1}
          value={percent}
          disabled={!available}
          aria-label={t("remote.hostVolume.volume")}
          onChange={(event) => {
            const next = Number(event.currentTarget.value);
            setDraft(next);
            change({ percent: next });
          }}
        />
        <output className="remote-volume-value">{available ? `${percent}%` : "—"}</output>
      </div>
      <div className="remote-volume-row remote-volume-actions">
        <button
          type="button"
          disabled={!available}
          onClick={() => {
            setDraft(100);
            setVolume((current) => (current ? { ...current, muted: false } : current));
            change({ percent: 100, muted: false });
          }}
        >
          <RotateCcw aria-hidden="true" />
          <span>{t("remote.hostVolume.reset")}</span>
        </button>
        <button type="button" onClick={() => void load()}>
          {t("remote.hostVolume.refresh")}
        </button>
      </div>
      {error && (
        <p role="alert" className="remote-volume-note">
          {t(`remote.hostVolume.errors.${error}`)}
        </p>
      )}
    </section>
  );
}
