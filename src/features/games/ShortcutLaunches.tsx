import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useBoxSyncQuestion } from "./boxSync";
import { launchErrorKey, launchGame } from "./useGameLaunch";
import { useGameTitle } from "./useGameTitle";

type Failure = { id: number; gameId: string; errorKey: string };

function showWindow() {
  invoke("show_main_window").catch((error: unknown) => console.error("Failed to show the window:", error));
}

/**
 * Starts the games desktop shortcuts ask for, as the launch button would. Primula stays where it
 * is unless the player has to choose a version of the box or read why a game did not start.
 */
export function ShortcutLaunches() {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  const question = useBoxSyncQuestion();
  const [launching, setLaunching] = useState(0);
  const [failures, setFailures] = useState<Failure[]>([]);
  const nextId = useRef(0);
  // Read when a shortcut asks, so that the subscription stays the same across renders.
  const latestT = useRef(t);
  latestT.current = t;

  useEffect(() => {
    if (launching > 0 && question) showWindow();
  }, [launching, question]);

  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | undefined;

    async function start(gameId: string) {
      setLaunching((count) => count + 1);
      try {
        await launchGame(gameId, latestT.current, { isActive: () => !stopped, onNotice: () => {} });
      } catch (reason) {
        console.error("Failed to launch a game from its shortcut:", reason);
        // The player cancelled it themselves, so there is nothing to tell.
        if (reason !== "launch_cancelled" && !stopped) {
          const failure = { id: nextId.current++, gameId, errorKey: launchErrorKey(reason) };
          setFailures((current) => [...current, failure]);
          showWindow();
        }
      } finally {
        setLaunching((count) => count - 1);
      }
    }

    async function takeLaunches() {
      // Left to the next subscription, as React subscribes twice in development.
      if (stopped) return;
      try {
        const gameIds = await invoke<string[]>("take_shortcut_launches");
        if (!stopped) for (const gameId of gameIds) void start(gameId);
      } catch (error) {
        console.error("Failed to take the games shortcuts asked for:", error);
      }
    }

    listen("shortcut-launch-requested", () => void takeLaunches())
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch((error: unknown) => console.error("Failed to subscribe to shortcut launches:", error))
      // A shortcut that started Primula asked before the window listened.
      .finally(() => void takeLaunches());
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, []);

  return failures.map((failure) => (
    <div
      key={failure.id}
      role="alert"
      className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive"
    >
      <span className="break-words">
        {t("games.shortcut.launchFailed", {
          title: gameTitle(failure.gameId, null) ?? t("games.unknownTitle"),
          error: t(failure.errorKey),
        })}
      </span>
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={() => setFailures((current) => current.filter((item) => item.id !== failure.id))}
      >
        {t("common.close")}
      </Button>
    </div>
  ));
}
