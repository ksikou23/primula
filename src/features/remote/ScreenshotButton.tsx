import { useEffect, useState } from "react";
import { Camera, Check } from "lucide-react";
import { useTranslation } from "react-i18next";

type RemoteRequest = (path: string, body: object) => Promise<unknown>;

const SAVED_MS = 2000;
const errorKeys: Record<string, string> = {
  window_not_found: "screenshots.errors.windowNotFound",
  window_minimized: "screenshots.errors.windowMinimized",
  capture_failed: "screenshots.errors.captureFailed",
  save_failed: "screenshots.errors.saveFailed",
  screenshot_busy: "screenshots.errors.busy",
  unknown_outcome: "remote.screenshotUnknown",
};

/** Saves a screenshot of the streamed game on the PC, telling only failures through `onError`. */
export function ScreenshotButton({
  request,
  disabled,
  onError,
}: {
  request: RemoteRequest;
  disabled: boolean;
  onError: (message: string) => void;
}) {
  const { t } = useTranslation();
  const [state, setState] = useState<"idle" | "busy" | "saved">("idle");

  useEffect(() => {
    if (state !== "saved") return;
    const timer = window.setTimeout(() => setState("idle"), SAVED_MS);
    return () => window.clearTimeout(timer);
  }, [state]);

  async function take() {
    setState("busy");
    onError("");
    try {
      await request("/api/game/screenshot", {});
      setState("saved");
    } catch (reason) {
      setState("idle");
      const code = reason instanceof Error ? reason.message : "";
      // The app is already leaving for the pairing or lock screen.
      if (code === "unauthorized") return;
      console.error("Failed to take a screenshot:", reason);
      onError(t(errorKeys[code] ?? "screenshots.errors.failed"));
    }
  }

  return (
    // The label stays the same, as a longer one would not fit among the stream's buttons; the check mark and the color
    // tell that it was saved.
    <button
      onClick={() => void take()}
      disabled={disabled || state === "busy"}
      className={state === "saved" ? "remote-screenshot-saved" : undefined}
    >
      {state === "saved" ? <Check aria-hidden="true" /> : <Camera aria-hidden="true" />}
      <span>{t("screenshots.take")}</span>
      <span aria-live="polite" className="remote-visually-hidden">
        {state === "saved" ? t("remote.screenshotSaved") : ""}
      </span>
    </button>
  );
}
