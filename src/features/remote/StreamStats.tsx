import { useEffect, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import type { StreamQuality } from "./deviceSettings";
import {
  calculateReceivedBitrates,
  type ReceivedBitrates,
  type ReceivedMediaSample,
  type ReceivedVideoCounters,
  type RemoteConnection,
} from "./remoteConnection";

type VideoInfo = { width: number; height: number; fps: number | null; fpsAvailable: boolean };

function count(value: number | null | undefined): string {
  return value == null ? "-" : String(value);
}

/**
 * The stream's quality, with its resolution, presented frame rate, bitrates, video loss counters and remote address
 * measured while measuring is set.
 */
export function StreamStats({
  video,
  connection,
  measuring,
  quality,
}: {
  video: RefObject<HTMLVideoElement | null>;
  connection: RefObject<RemoteConnection | null>;
  measuring: boolean;
  /** The quality the stream was started with, or null while it is unknown. */
  quality: StreamQuality | null;
}) {
  const { t } = useTranslation();
  const [videoInfo, setVideoInfo] = useState<VideoInfo | null>(null);
  const [bitrates, setBitrates] = useState<ReceivedBitrates | null>(null);
  const [videoCounters, setVideoCounters] = useState<ReceivedVideoCounters | null>(null);
  const [remoteAddress, setRemoteAddress] = useState<string | null | undefined>(undefined);
  const [statsError, setStatsError] = useState(false);

  useEffect(() => {
    setVideoInfo(null);
    const element = video.current;
    if (!measuring || !element) return;

    const fpsAvailable = typeof element.requestVideoFrameCallback === "function";
    let active = true;
    let request: number | undefined;
    let latestFrames: number | undefined;
    let previousFrames: number | undefined;
    let previousTime: number | undefined;
    if (fpsAvailable) {
      const onFrame: VideoFrameRequestCallback = (now, metadata) => {
        if (!active) return;
        latestFrames = metadata.presentedFrames;
        if (previousFrames === undefined) {
          previousFrames = latestFrames;
          previousTime = now;
        }
        request = element.requestVideoFrameCallback(onFrame);
      };
      request = element.requestVideoFrameCallback(onFrame);
    }

    const update = () => {
      const now = performance.now();
      let fps: number | null = null;
      if (
        latestFrames !== undefined &&
        previousFrames !== undefined &&
        previousTime !== undefined &&
        now > previousTime
      ) {
        if (latestFrames >= previousFrames) fps = ((latestFrames - previousFrames) * 1000) / (now - previousTime);
        previousFrames = latestFrames;
        previousTime = now;
      }
      setVideoInfo({ width: element.videoWidth, height: element.videoHeight, fps, fpsAvailable });
    };
    update();
    const timer = window.setInterval(update, 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
      if (request !== undefined && typeof element.cancelVideoFrameCallback === "function") {
        element.cancelVideoFrameCallback(request);
      }
    };
  }, [measuring, video]);

  useEffect(() => {
    setBitrates(null);
    setVideoCounters(null);
    setRemoteAddress(undefined);
    setStatsError(false);
    const current = connection.current;
    if (!measuring || !current) return;
    let active = true;
    let timeout: number | undefined;
    let previous: ReceivedMediaSample[] | null = null;
    let errorReported = false;
    const sample = async () => {
      try {
        const next = await current.getReceivedStats();
        if (!active) return;
        setBitrates(previous ? calculateReceivedBitrates(previous, next.samples) : null);
        setVideoCounters(next.video);
        setRemoteAddress(next.remoteAddress);
        previous = next.samples;
        setStatsError(false);
        errorReported = false;
      } catch (reason) {
        if (!active) return;
        if (!errorReported) console.error("Failed to read stream statistics:", reason);
        errorReported = true;
        previous = null;
        setBitrates(null);
        setVideoCounters(null);
        setRemoteAddress(undefined);
        setStatsError(true);
      }
      if (active) timeout = window.setTimeout(() => void sample(), 1000);
    };
    void sample();
    return () => {
      active = false;
      window.clearTimeout(timeout);
    };
  }, [measuring, connection]);

  return (
    <div className="remote-stream-stats">
      {!videoInfo ? (
        t("remote.videoInfoWaiting")
      ) : (
        <>
          <div>
            {t("remote.streamQuality")}:{" "}
            {quality ? t(`remote.streamQualities.${quality}`) : t("remote.videoInfoWaiting")}
          </div>
          <div>
            {t("remote.videoResolution")}:{" "}
            {videoInfo.width && videoInfo.height
              ? `${videoInfo.width} × ${videoInfo.height}`
              : t("remote.videoInfoWaiting")}
          </div>
          <div>
            {t("remote.videoFps")}:{" "}
            {!videoInfo.fpsAvailable
              ? t("remote.videoFpsUnavailable")
              : videoInfo.fps === null
                ? t("remote.videoInfoWaiting")
                : `${videoInfo.fps.toFixed(1)} fps`}
          </div>
          {statsError ? (
            <div role="alert">{t("remote.streamStatsError")}</div>
          ) : (
            <>
              <div>
                {t("remote.videoBitrate")}:{" "}
                {bitrates?.video == null
                  ? t("remote.videoInfoWaiting")
                  : `${(bitrates.video / 1_000_000).toFixed(2)} Mbps`}
              </div>
              <div>
                {t("remote.audioBitrate")}:{" "}
                {bitrates?.audio == null ? t("remote.videoInfoWaiting") : `${(bitrates.audio / 1000).toFixed(1)} kbps`}
              </div>
              <div>
                {t("remote.videoPacketsLost")}: {count(videoCounters?.packetsLost)}
              </div>
              <div>
                {t("remote.videoRecoveryRequests")}: {count(videoCounters?.nackCount)} /{" "}
                {count(videoCounters?.pliCount)}
              </div>
              <div>
                {t("remote.videoFreezes")}: {count(videoCounters?.freezeCount)} / {count(videoCounters?.framesDropped)}
              </div>
              <div>
                {t("remote.remoteAddress")}:{" "}
                {remoteAddress === undefined
                  ? t("remote.videoInfoWaiting")
                  : (remoteAddress ?? t("remote.remoteAddressUnavailable"))}
              </div>
            </>
          )}
        </>
      )}
    </div>
  );
}
