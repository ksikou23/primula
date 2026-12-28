import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Volume2, VolumeX } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

type Volume = { percent: number; muted: boolean };
type RoutedOutput = { id: string; name: string | null };
/** `outputs` lists devices other than the default output; `null` when routing cannot be read. */
export type RunningGameAudioState = { volume: Volume | null; outputs: RoutedOutput[] | null; isolated: boolean };
/** A periodic reading of a game's audio, and when it was requested. */
export type RunningGameAudioReading = {
  requestedAt: number;
  result: { audio: RunningGameAudioState } | { error: unknown };
};
type VolumeChange = { percent?: number; muted?: boolean };

const SEND_INTERVAL_MS = 150;
const knownErrors = new Set(["audio_unavailable", "output_isolated", "output_reset_failed", "invalid_volume"]);

/**
 * Controls a running game's volume and mute, and sends it back to the default output when routed elsewhere.
 * `reading` is the latest periodic reading, which the running games list requests for all games at once.
 */
export function RunningGameAudio({
  gameId,
  title,
  reading,
}: {
  gameId: string;
  title: string;
  reading: RunningGameAudioReading | undefined;
}) {
  const { t } = useTranslation();
  const [audio, setAudio] = useState<RunningGameAudioState | null>(null);
  const [draft, setDraft] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [resetting, setResetting] = useState(false);
  const queued = useRef<VolumeChange | null>(null);
  const sending = useRef(false);
  const lastSent = useRef(0);
  /** When the last change finished; readings requested before it may predate the change. */
  const lastChanged = useRef(0);
  const timer = useRef<number | undefined>(undefined);
  const mounted = useRef(true);

  function fail(reason: unknown) {
    // The list of running games can lag behind a game that just exited; show the controls as unavailable.
    if (reason === "game_not_running") {
      setAudio(null);
      setDraft(null);
      setError(null);
      return;
    }
    console.error("Failed to control running game audio:", reason);
    setError(typeof reason === "string" && knownErrors.has(reason) ? reason : "default");
  }

  async function send() {
    timer.current = undefined;
    const change = queued.current;
    if (!change || sending.current) return;
    queued.current = null;
    sending.current = true;
    lastSent.current = Date.now();
    try {
      const result = await invoke<RunningGameAudioState>("set_running_game_volume", {
        gameId,
        percent: change.percent ?? null,
        muted: change.muted ?? null,
      });
      if (!mounted.current) return;
      setError(null);
      setAudio(result);
      if (!queued.current) setDraft((current) => (current === result.volume?.percent ? null : current));
    } catch (reason) {
      if (!mounted.current) return;
      queued.current = null;
      setDraft(null);
      fail(reason);
    } finally {
      sending.current = false;
      lastChanged.current = Date.now();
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

  async function resetOutput() {
    setResetting(true);
    setError(null);
    try {
      const result = await invoke<RunningGameAudioState>("reset_running_game_output", { gameId });
      if (mounted.current) setAudio(result);
    } catch (reason) {
      if (mounted.current) fail(reason);
    } finally {
      lastChanged.current = Date.now();
      if (mounted.current) setResetting(false);
    }
  }

  useEffect(() => {
    // A pending slider change or reset would be overwritten by an older reading.
    if (!reading || sending.current || queued.current || resetting) return;
    if (reading.requestedAt < lastChanged.current) return;
    if ("audio" in reading.result) {
      setAudio(reading.result.audio);
      setError(null);
    } else {
      fail(reading.result.error);
    }
    // Runs only for a new reading, so a reading is applied once.
    // eslint-disable-next-line react-hooks/exhaustive-deps -- see above
  }, [reading]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      window.clearTimeout(timer.current);
      timer.current = undefined;
      // Deliver the last slider position even when the game leaves the list mid-drag.
      const change = queued.current;
      queued.current = null;
      if (change) {
        invoke("set_running_game_volume", {
          gameId,
          percent: change.percent ?? null,
          muted: change.muted ?? null,
        }).catch((reason: unknown) => console.error("Failed to control running game audio:", reason));
      }
    };
  }, [gameId]);

  const volume = audio?.volume ?? null;
  const percent = draft ?? volume?.percent ?? 0;
  const muted = volume?.muted ?? false;
  const outputs = audio?.outputs ?? [];

  // Wraps Japanese at phrase boundaries and evens out line lengths in this narrow column.
  return (
    <div className="flex max-w-xs flex-col items-end gap-1 text-right text-balance [word-break:auto-phrase]">
      <div className="flex items-center gap-2">
        <Button
          type="button"
          variant={muted ? "destructive" : "outline"}
          size="icon-sm"
          aria-pressed={muted}
          aria-label={t(muted ? "home.audio.unmute" : "home.audio.mute", { title })}
          title={t(muted ? "home.audio.unmute" : "home.audio.mute", { title })}
          disabled={!volume}
          onClick={() => {
            setAudio((current) =>
              current?.volume ? { ...current, volume: { ...current.volume, muted: !muted } } : current,
            );
            change({ muted: !muted });
          }}
        >
          {muted ? <VolumeX aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
        </Button>
        <input
          type="range"
          min={0}
          max={100}
          step={1}
          value={percent}
          disabled={!volume}
          aria-label={t("home.audio.volume", { title })}
          className="w-40 min-w-0 accent-primary disabled:opacity-50"
          onChange={(event) => {
            const next = Number(event.currentTarget.value);
            setDraft(next);
            change({ percent: next });
          }}
        />
        <output className="w-12 shrink-0 text-right text-sm tabular-nums">{volume ? `${percent}%` : "—"}</output>
      </div>
      {audio && !volume && <p className="text-sm text-muted-foreground">{t("home.audio.noAudio")}</p>}
      {outputs.length > 0 && (
        <div className="flex flex-col items-end gap-1">
          <p className="min-w-0 text-sm text-muted-foreground">
            {t("home.audio.output", {
              devices: outputs.map((output) => output.name ?? t("home.audio.unknownDevice")).join(", "),
            })}
          </p>
          {audio?.isolated ? (
            <p className="text-sm text-muted-foreground">{t("home.audio.isolated")}</p>
          ) : (
            <Button type="button" variant="outline" size="sm" disabled={resetting} onClick={() => void resetOutput()}>
              {t("home.audio.resetOutput")}
            </Button>
          )}
        </div>
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t(`home.audio.errors.${error}`)}
        </p>
      )}
    </div>
  );
}
