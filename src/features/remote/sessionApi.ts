export type StreamGame = { gameId: string; title: string | null };

export function parseStreamGame(value: unknown): StreamGame | null {
  if (!value || typeof value !== "object" || !("gameId" in value) || !("title" in value)) {
    throw new Error("Invalid current game response");
  }
  const { gameId, title } = value;
  if (gameId === null) return null;
  if (typeof gameId !== "string" || (title !== null && typeof title !== "string")) {
    throw new Error("Invalid current game response");
  }
  return { gameId, title };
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

export async function sessionStatus(response: Response): Promise<{
  available: boolean;
  endReason: "window_closed" | "stopped" | "switched" | "failed" | null;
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
