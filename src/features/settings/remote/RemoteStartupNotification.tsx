import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { remoteErrorKey } from "./remoteError";

type StartupStatus = { starting: boolean; error: string | null };

/** The remote may also fail later, when it is restarted after it stopped. */
const IDLE_CHECK_MS = 10_000;

export function RemoteStartupNotification() {
  const { t } = useTranslation();
  const [error, setError] = useState("");
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    let active = true;
    let timer: number | undefined;
    async function check() {
      try {
        const status = await invoke<StartupStatus>("get_remote_startup_status");
        if (!active) return;
        setError(status.error ?? "");
        if (!status.error) setDismissed(false);
        timer = window.setTimeout(() => void check(), status.starting || status.error ? 2000 : IDLE_CHECK_MS);
      } catch (reason) {
        console.error("Failed to load remote startup status:", reason);
        if (active) {
          setError(String(reason));
          timer = window.setTimeout(() => void check(), 2000);
        }
      }
    }
    void check();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, []);

  if (!error || dismissed) return null;
  const errorKey = remoteErrorKey(error);
  return (
    <div role="alert" className="flex items-center justify-between gap-4 pt-4 text-sm text-destructive">
      <span className="break-all">
        {t("remoteAdmin.autoStartError")}: {errorKey ? t(errorKey) : error}
      </span>
      <Button type="button" variant="outline" size="sm" onClick={() => setDismissed(true)}>
        {t("common.close")}
      </Button>
    </div>
  );
}
