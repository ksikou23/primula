import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";

type AudioNotice = {
  id: number;
  kind: "collision" | "cleanupFailure" | "manualReview" | "restoreFailure" | "journalFailure" | "informationFailure";
  executableName: string;
};

export function AudioNotifications() {
  const { t } = useTranslation();
  const [notices, setNotices] = useState<AudioNotice[]>([]);
  const [error, setError] = useState(false);
  const [failedNoticeId, setFailedNoticeId] = useState<number | null>(null);
  const [shutdownError, setShutdownError] = useState(false);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [shutdownFailed, setShutdownFailed] = useState(false);
  const showError = useDelayedNotice(error);
  const informationFailure = notices.find((notice) => notice.kind === "informationFailure");
  const showInformationFailure = useDelayedNotice(informationFailure !== undefined, informationFailure?.id);
  const visibleNotices = notices.filter((notice) => notice.kind !== "informationFailure" || showInformationFailure);

  useEffect(() => {
    let cancelled = false;
    let loading = false;
    async function load() {
      if (loading) return;
      loading = true;
      try {
        const [next, shutdown] = await Promise.all([
          invoke<AudioNotice[]>("get_audio_notices"),
          invoke<{ shutdownFailed: boolean }>("get_audio_shutdown_status"),
        ]);
        if (!cancelled) {
          setNotices(next);
          setFailedNoticeId((id) => (id !== null && next.some((notice) => notice.id === id) ? id : null));
          setShutdownFailed(shutdown.shutdownFailed);
          setError(false);
        }
      } catch (error) {
        if (!cancelled) {
          console.error("Failed to retrieve audio notices:", error);
          setError(true);
        }
      } finally {
        loading = false;
      }
    }
    void load();
    const timer = window.setInterval(() => void load(), 1000);
    function onVisibilityChange() {
      if (document.visibilityState === "visible") void load();
    }
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, []);

  async function dismiss(notice: AudioNotice) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      await invoke(notice.kind === "manualReview" ? "acknowledge_audio_review" : "dismiss_audio_notice", {
        id: notice.id,
      });
      setNotices((current) => current.filter((item) => item.id !== notice.id));
      setFailedNoticeId(null);
    } catch (error) {
      console.error("Failed to dismiss audio notice:", error);
      setFailedNoticeId(notice.id);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  async function resolveShutdown(force: boolean) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      await invoke("resolve_audio_shutdown", { force });
      setShutdownError(false);
    } catch (error) {
      console.error("Failed to resolve audio shutdown:", error);
      setShutdownError(true);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return (
    <>
      {(showError || failedNoticeId !== null || visibleNotices.length > 0) && (
        <div className="space-y-2 px-4 pt-4">
          {showError && (
            <p role="alert" className="text-sm text-destructive">
              {t("audio.statusError")}
            </p>
          )}
          {failedNoticeId !== null && (
            <p role="alert" className="text-sm text-destructive">
              {t("audio.actionError")}
            </p>
          )}
          {visibleNotices.map((notice) => (
            <div
              key={notice.id}
              role="status"
              className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-3 text-sm"
            >
              <span>{t(`audio.${notice.kind}`, { executableName: notice.executableName })}</span>
              <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void dismiss(notice)}>
                {t(notice.kind === "manualReview" ? "audio.confirmAndDelete" : "common.close")}
              </Button>
            </div>
          ))}
        </div>
      )}
      <AlertDialog.Root open={shutdownFailed}>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("audio.shutdownTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("audio.shutdownDescription")}
            </AlertDialog.Description>
            {shutdownError && (
              <p role="alert" className="text-sm text-destructive">
                {t("audio.actionError")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button type="button" variant="outline" disabled={busy} onClick={() => void resolveShutdown(false)}>
                {t("audio.retry")}
              </Button>
              <Button type="button" variant="destructive" disabled={busy} onClick={() => void resolveShutdown(true)}>
                {t("audio.quitAnyway")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
