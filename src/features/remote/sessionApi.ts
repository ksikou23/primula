import { STREAM_QUALITIES, type StreamQuality } from "./deviceSettings";

// The quality is the one the stream was started with, which may differ from this browser's setting.
export type StreamGame = { gameId: string; title: string | null; quality: StreamQuality | null };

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
  return { gameId, title, quality: quality as StreamQuality | null };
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

export type StreamEndReason = "window_closed" | "stopped" | "switched" | "failed";

/** The notice telling why a stream ended, or null when it failed or the reason is unknown. */
export function endNoticeKey(reason: StreamEndReason | null): string | null {
  switch (reason) {
    case "window_closed":
      return "remote.windowClosed";
    case "switched":
      return "remote.streamSwitched";
    case "stopped":
      return "remote.streamStopped";
    default:
      return null;
  }
}

export async function sessionStatus(response: Response): Promise<{
  available: boolean;
  endReason: StreamEndReason | null;
  switchedStreamIds: string[];
}> {
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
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
    available: result.streamAvailable,
    endReason: result.streamEndReason,
    switchedStreamIds: result.switchedStreamIds,
  };
}
