import { useEffect, useRef, useState } from "react";
import { RotateCcw, Volume2, VolumeX, X } from "lucide-react";
import { useTranslation } from "react-i18next";

export type HostVolume = { percent: number; muted: boolean };
/** `volume` is the game's own volume; `capture` is the remote service's capture volume, which only affects the stream. */
export type VolumeState = { volume: HostVolume | null; capture: HostVolume | null; captureName: string | null };
/** A lowered capture volume and the executable name the PC's volume mixer shows it under. */
export type CaptureNotice = { capture: HostVolume; name: string | null };
type VolumeChange = { percent?: number; muted?: boolean };
type RemoteRequest = (path: string, body: object) => Promise<unknown>;

const SEND_INTERVAL_MS = 150;
const knownErrors = new Set(["not_viewing", "game_not_running", "volume_unavailable", "unknown_outcome"]);

function parseHostVolume(volume: unknown): HostVolume | null {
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

export function parseVolumeState(value: unknown): VolumeState {
  if (
    !value ||
    typeof value !== "object" ||
    !("volume" in value) ||
    !("capture" in value) ||
    !("captureName" in value) ||
    (value.captureName !== null && typeof value.captureName !== "string")
  ) {
    throw new Error("Invalid volume response");
  }
  return {
    volume: parseHostVolume(value.volume),
    capture: parseHostVolume(value.capture),
    captureName: value.captureName,
  };
}

export function captureNotice(state: VolumeState): CaptureNotice | null {
  return captureVolumeChanged(state.capture) ? { capture: state.capture, name: state.captureName } : null;
}

export function captureVolumeChanged(capture: HostVolume | null): capture is HostVolume {
  return capture !== null && (capture.muted || capture.percent < 100);
}

/** Offers to restore the stream capture volume after it was lowered or muted in the PC's volume mixer. */
export function CaptureVolumeNotice({
  notice: { capture, name },
  request,
  onReset,
  onClose,
}: {
  notice: CaptureNotice;
  request: RemoteRequest;
  onReset: (state: VolumeState) => void;
  onClose?: () => void;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  async function reset() {
    setBusy(true);
    setFailed(false);
    try {
      onReset(parseVolumeState(await request("/api/game/volume/capture/reset", {})));
    } catch (reason) {
      if (reason instanceof Error && reason.message === "unauthorized") return;
      console.error("Failed to reset the stream capture volume:", reason);
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="remote-capture-notice" role="status">
      <p className="remote-volume-note">
        {t(capture.muted ? "remote.hostVolume.captureMuted" : "remote.hostVolume.captureLowered", {
          percent: capture.percent,
          name: name ?? "primula-remote",
        })}
      </p>
      <div className="remote-volume-row remote-volume-actions">
        <button type="button" className="remote-confirm-primary" disabled={busy} onClick={() => void reset()}>
          <RotateCcw aria-hidden="true" />
          <span>{t("remote.hostVolume.resetCapture")}</span>
        </button>
        {onClose && (
          <button type="button" onClick={onClose}>
            {t("remote.hostVolume.dismissCapture")}
          </button>
        )}
      </div>
      {failed && (
        <p role="alert" className="remote-volume-note">
          {t("remote.hostVolume.errors.default")}
        </p>
      )}
    </div>
  );
}

/** Controls the PC-side volume of the streamed game. Slider changes are sent at most every 150 ms. */
export function HostVolumePanel({ request, onClose }: { request: RemoteRequest; onClose: () => void }) {
  const { t } = useTranslation();
  const [volume, setVolume] = useState<HostVolume | null | undefined>(undefined);
  const [notice, setNotice] = useState<CaptureNotice | null>(null);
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
      const result = parseVolumeState(await requestRef.current("/api/game/volume", {}));
      if (!mounted.current) return;
      setVolume(result.volume);
      setNotice(captureNotice(result));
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
      const result = parseVolumeState(
        await requestRef.current("/api/game/volume/set", {
          percent: change.percent ?? null,
          muted: change.muted ?? null,
        }),
      );
      if (!mounted.current) return;
      setError(null);
      setVolume(result.volume);
      setNotice(captureNotice(result));
      if (!queued.current) setDraft((current) => (current === result.volume?.percent ? null : current));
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
      {notice && (
        <CaptureVolumeNotice
          notice={notice}
          request={request}
          onReset={(state) => {
            setVolume(state.volume);
            setNotice(captureNotice(state));
          }}
        />
      )}
    </section>
  );
}
