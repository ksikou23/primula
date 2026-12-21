import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { useGameTitle } from "../games/useGameTitle";
import { screenshotErrorKey } from "./screenshots";

/** Tells with a Windows notification that a screenshot taken with the hotkey failed, as the game is in front. */
export function ScreenshotNotifications() {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  // Read when a failure comes, so that the subscription stays the same across renders.
  const latest = useRef({ gameTitle, t });
  latest.current = { gameTitle, t };

  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | undefined;
    listen<{ gameId: string; error: string }>("screenshot-failed", ({ payload }) => {
      const { gameTitle, t } = latest.current;
      const title = gameTitle(payload.gameId, null) ?? t("games.unknownTitle");
      invoke("notify_screenshot_failed", {
        title: t("screenshots.failedTitle", { title }),
        body: t(screenshotErrorKey(payload.error)),
      }).catch((error: unknown) => console.error("Failed to notify a failed screenshot:", error));
    })
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch((error: unknown) => console.error("Failed to subscribe to screenshot failures:", error));
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, []);

  return null;
}
