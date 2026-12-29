import { titleForLanguage } from "../games/gameLanguage";
import { STREAM_QUALITIES, type StreamQuality } from "./deviceSettings";

// The quality is the one the stream was started with, which may differ from this browser's setting.
// `wheelMissing` is set when the PC reports that no mouse with a wheel is connected; older PCs do not report it.
export type StreamGame = {
  gameId: string;
  title: string | null;
  quality: StreamQuality | null;
  wheelMissing: boolean;
};

/** The title in this browser's language. Older PCs do not send a romanized one. */
export function remoteTitle(value: object & { title: string | null }): string | null {
  const romanized = "romanizedTitle" in value && typeof value.romanizedTitle === "string" ? value.romanizedTitle : null;
  return titleForLanguage(value.title, romanized, document.documentElement.lang);
}

export function parseStreamGame(value: unknown): StreamGame | null {
  if (!value || typeof value !== "object" || !("gameId" in value) || !("title" in value)) {
    throw new Error("Invalid current game response");
  }
  const { gameId, title } = value;
  if (gameId === null) return null;
  if (typeof gameId !== "string" || (title !== null && typeof title !== "string")) {
    throw new Error("Invalid current game response");
  }
  const quality =
    "quality" in value && STREAM_QUALITIES.includes(value.quality as StreamQuality) ? value.quality : null;
  const wheelMissing = "mouseWheel" in value && value.mouseWheel === false;
  return { gameId, title: remoteTitle({ ...value, title }), quality: quality as StreamQuality | null, wheelMissing };
}

/** How long the streamed game was played, as counted by Primula on its PC. */
export type StreamPlaytime = { sessionSeconds: number; totalSeconds: number };

/** The playtime in a current game response, or null when the PC does not know it or is too old to send it. */
export function parseStreamPlaytime(value: unknown): StreamPlaytime | null {
  if (!value || typeof value !== "object") throw new Error("Invalid current game response");
  const { sessionPlaytimeSeconds: session, totalPlaytimeSeconds: total } = value as Record<string, unknown>;
  const valid = (seconds: unknown): seconds is number => Number.isFinite(seconds) && (seconds as number) >= 0;
  return valid(session) && valid(total) ? { sessionSeconds: session, totalSeconds: total } : null;
}

export async function post(path: string, body: object, signal?: AbortSignal): Promise<Response> {
  return fetch(path, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
}

export async function streamAvailable(response: Response): Promise<boolean> {
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
    !("streamAvailable" in result) ||
    typeof result.streamAvailable !== "boolean"
  ) {
    throw new Error("Invalid remote session response");
  }
  return result.streamAvailable;
}

export type StreamEndReason = "window_closed" | "stopped" | "idle" | "switched" | "failed";

/** The notice telling why a stream ended, or null when it failed or the reason is unknown. */
export function endNoticeKey(reason: StreamEndReason | null): string | null {
  switch (reason) {
    case "window_closed":
      return "remote.windowClosed";
    case "switched":
      return "remote.streamSwitched";
    case "stopped":
      return "remote.streamStopped";
    case "idle":
      return "remote.streamIdle";
    default:
      return null;
  }
}

export type SessionStatus = {
  /** Whether the device must unlock with a passkey before using the remote. */
  locked: boolean;
  /** Whether the device asks for a passkey, so that it can be locked. */
  lockable: boolean;
  /** How long the app may stay in the background before it locks, as set on the PC. */
  backgroundLockMs: number;
  /** Whether the PC accepts a passkey registration now. */
  passkeyRegistration: boolean;
  available: boolean;
  /** Whether the stream is on another PC that was not asked about it, so `available` is not known yet. */
  streamPending: boolean;
  endReason: StreamEndReason | null;
  switchedStreamIds: string[];
};

export async function sessionStatus(response: Response): Promise<SessionStatus> {
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
    !("locked" in result) ||
    typeof result.locked !== "boolean" ||
    !("passkeyRegistration" in result) ||
    typeof result.passkeyRegistration !== "boolean" ||
    !("device" in result) ||
    !result.device ||
    typeof result.device !== "object" ||
    !("unlock" in result.device) ||
    (result.device.unlock !== "none" && result.device.unlock !== "passkey")
  ) {
    throw new Error("Invalid remote session response");
  }
  // A missing or invalid time locks on every return.
  const seconds = "background_lock_seconds" in result.device ? result.device.background_lock_seconds : 0;
  const lock = {
    locked: result.locked,
    lockable: result.device.unlock === "passkey",
    backgroundLockMs: typeof seconds === "number" && Number.isFinite(seconds) && seconds > 0 ? seconds * 1000 : 0,
    passkeyRegistration: result.passkeyRegistration,
  };
  // A locked session tells nothing about the stream.
  if (result.locked) return { ...lock, available: false, streamPending: false, endReason: null, switchedStreamIds: [] };
  if (
    !("streamAvailable" in result) ||
    typeof result.streamAvailable !== "boolean" ||
    !("streamEndReason" in result) ||
    (result.streamEndReason !== null &&
      result.streamEndReason !== "window_closed" &&
      result.streamEndReason !== "stopped" &&
      result.streamEndReason !== "switched" &&
      result.streamEndReason !== "failed") ||
    !("switchedStreamIds" in result) ||
    !Array.isArray(result.switchedStreamIds) ||
    !result.switchedStreamIds.every((id: unknown) => typeof id === "string") ||
    (result.streamAvailable && result.streamEndReason !== null)
  ) {
    throw new Error("Invalid remote session response");
  }
  return {
    ...lock,
    available: result.streamAvailable,
    streamPending: "streamPending" in result && result.streamPending === true,
    // Older PCs do not send the mark.
    endReason: "streamIdle" in result && result.streamIdle === true ? "idle" : result.streamEndReason,
    switchedStreamIds: result.switchedStreamIds,
  };
}
