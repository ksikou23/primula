import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import type { PlaytimeStatus } from "./playtime";

export function PlaytimeNotifications() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<PlaytimeStatus | null>(null);
  const [error, setError] = useState(false);
  const [failedNoticeIds, setFailedNoticeIds] = useState<Set<number>>(() => new Set());
  const [shutdownError, setShutdownError] = useState(false);
  const showError = useDelayedNotice(error);
  const [resolving, setResolving] = useState(false);
  const busy = useRef(false);

  useEffect(() => {
    let cancelled = false;
    let loading = false;
    async function load() {
      if (loading) return;
      loading = true;
      try {
        const next = await invoke<PlaytimeStatus>("get_playtime_status");
        if (!cancelled) {
          setStatus(next);
          setError(false);
        }
      } catch (error) {
        if (!cancelled) {
          console.error("Failed to retrieve playtime status:", error);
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

  async function dismiss(id: number) {
    try {
      await invoke("dismiss_playtime_notice", { id });
      setStatus(
        (current) =>
          current && {
            ...current,
            notices: current.notices.filter((notice) => notice.id !== id),
          },
      );
      setFailedNoticeIds((current) => {
        const next = new Set(current);
        next.delete(id);
        return next;
      });
    } catch (error) {
      console.error("Failed to dismiss playtime notice:", error);
      setFailedNoticeIds((current) => new Set(current).add(id));
    }
  }

  async function resolve(discard: boolean) {
    if (busy.current) return;
    busy.current = true;
    setResolving(true);
    try {
      await invoke("resolve_playtime_shutdown", { discard });
      setShutdownError(false);
    } catch (error) {
      console.error("Failed to resolve playtime shutdown:", error);
      setShutdownError(true);
    } finally {
      busy.current = false;
      setResolving(false);
    }
  }

  return (
    <>
      {(showError || failedNoticeIds.size > 0 || (status && status.notices.length > 0)) && (
        <div className="space-y-2 px-4 pt-4">
          {showError && (
            <p role="alert" className="text-sm text-destructive">
              {t("playtime.statusError")}
            </p>
          )}
          {failedNoticeIds.size > 0 && (
            <div role="alert" className="flex items-center justify-between gap-4 text-sm text-destructive">
              <span>{t("playtime.actionError")}</span>
              <Button type="button" variant="outline" size="sm" onClick={() => setFailedNoticeIds(new Set())}>
                {t("common.close")}
              </Button>
            </div>
          )}
          {status?.notices.map((notice) => (
            <div
              key={notice.id}
              role="status"
              className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-3 text-sm"
            >
              <span>{t(`playtime.notice.${notice.kind}`)}</span>
              <Button type="button" variant="outline" size="sm" onClick={() => void dismiss(notice.id)}>
                {t("common.close")}
              </Button>
            </div>
          ))}
        </div>
      )}
      <AlertDialog.Root open={status?.shutdownFailed ?? false}>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("playtime.shutdownTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("playtime.shutdownDescription")}
            </AlertDialog.Description>
            {shutdownError && (
              <p role="alert" className="text-sm text-destructive">
                {t("playtime.actionError")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button type="button" variant="outline" disabled={resolving} onClick={() => void resolve(false)}>
                {t("playtime.retry")}
              </Button>
              <Button type="button" variant="destructive" disabled={resolving} onClick={() => void resolve(true)}>
                {t("playtime.discardAndQuit")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
