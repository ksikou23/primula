import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { boxInstallErrorKey } from "./boxInstall";

/**
 * Makes a new box under a temporary name. An installer is started in it; a game that is `copied`
 * is left to be copied into it.
 */
export function BoxInstallStart({
  path,
  copied,
  onStarting,
  onStarted,
  onCancel,
}: {
  path: string;
  copied: boolean;
  onStarting: (starting: boolean) => void;
  onStarted: (boxName: string) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function start() {
    setStarting(true);
    onStarting(true);
    setError(null);
    try {
      const boxName = copied
        ? await invoke<string>("make_box_for_copy")
        : await invoke<string>("start_box_install", { path });
      onStarting(false);
      onStarted(boxName);
    } catch (reason) {
      console.error("Failed to start an installer in a box:", reason);
      onStarting(false);
      setStarting(false);
      setError(boxInstallErrorKey(reason));
    }
  }

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void start();
      }}
    >
      {starting && (
        <p role="status" className="text-sm text-muted-foreground">
          {t(copied ? "games.boxInstall.makingBox" : "games.boxInstall.starting")}
        </p>
      )}
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
      <div className="flex justify-end gap-2">
        <Button type="button" variant="outline" disabled={starting} onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" autoFocus disabled={starting}>
          {t(copied ? "games.boxInstall.startCopy" : "games.boxInstall.start")}
        </Button>
      </div>
    </form>
  );
}
