import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { watchBackendChanges } from "@/lib/backendChanges";
import { refreshSandboxieSettings, useSettingsSnapshot } from "@/settings";
import { useGameTitle } from "./useGameTitle";

type Notice = {
  key: string;
  kind: "switch" | "multipleBoxes";
  gameId: string;
  title: string;
  boxes: string[];
};

export function SandboxieNotifications() {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  const { sandboxie } = useSettingsSnapshot();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [failed, setFailed] = useState(false);
  const [unavailable, setUnavailable] = useState(false);
  const [settingsFailed, setSettingsFailed] = useState(false);
  const [actionError, setActionError] = useState(false);
  const [selected, setSelected] = useState<Notice | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const showError = useDelayedNotice(failed);

  useEffect(() => {
    if (!sandboxie) void refreshSandboxieSettings().then((ok) => setSettingsFailed(!ok));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only on mount
  }, []);
  useEffect(() => {
    if (!sandboxie?.enabled) return;
    let active = true;
    async function load() {
      try {
        const snapshot = await invoke<{ notices: Notice[]; failed: boolean; unavailable: boolean }>(
          "get_sandboxie_notices",
        );
        if (active) {
          setNotices(snapshot.notices);
          setFailed(snapshot.failed);
          setUnavailable(snapshot.unavailable);
          if (snapshot.unavailable) setSelected(null);
        }
        return true;
      } catch (error) {
        console.error("Failed to load Sandboxie notices:", error);
        if (active) setFailed(true);
        return false;
      }
    }
    const stop = watchBackendChanges("sandboxie-notices-changed", load, { retryMs: 5000 });
    return () => {
      active = false;
      stop();
    };
  }, [sandboxie?.enabled]);

  async function act(notice: Notice, accept: boolean) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setActionError(false);
    try {
      await invoke(accept ? "accept_sandboxie_notice" : "dismiss_sandboxie_notice", { key: notice.key });
      setNotices((current) => current.filter((item) => item.key !== notice.key));
      setSelected(null);
    } catch (error) {
      console.error("Failed to resolve Sandboxie notice:", error);
      setActionError(true);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  if (!sandboxie?.enabled)
    return settingsFailed && !sandboxie ? (
      <div role="alert" className="flex items-center gap-2 pt-4 text-sm text-destructive">
        {t("settings.launch.sandboxie.loadError")}
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => void refreshSandboxieSettings().then((ok) => setSettingsFailed(!ok))}
        >
          {t("audio.retry")}
        </Button>
      </div>
    ) : null;
  return (
    <>
      {(unavailable || showError || actionError || notices.length > 0) && (
        <div className="space-y-2 pt-4">
          {unavailable && (
            <p role="alert" className="text-sm text-destructive">
              {t("sandboxieNotices.unavailable")}
            </p>
          )}
          {showError && (
            <p role="alert" className="text-sm text-destructive">
              {t("sandboxieNotices.statusError")}
            </p>
          )}
          {actionError && (
            <p role="alert" className="text-sm text-destructive">
              {t("sandboxieNotices.actionError")}
            </p>
          )}
          {notices.map((notice) => (
            <div
              key={notice.key}
              role="status"
              className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-3 text-sm"
            >
              <span>
                {t(notice.kind === "switch" ? "sandboxieNotices.switchDescription" : "sandboxieNotices.multipleBoxes", {
                  title: gameTitle(notice.gameId, notice.title),
                  boxes: notice.boxes.join(", "),
                })}
              </span>
              <div className="flex gap-2">
                {notice.kind === "switch" && (
                  <Button type="button" size="sm" disabled={busy} onClick={() => setSelected(notice)}>
                    {t("sandboxieNotices.apply")}
                  </Button>
                )}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  onClick={() => void act(notice, false)}
                >
                  {t("common.close")}
                </Button>
              </div>
            </div>
          ))}
        </div>
      )}
      <AlertDialog.Root
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setSelected(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t("sandboxieNotices.confirmTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("sandboxieNotices.confirmDescription", {
                title: selected && gameTitle(selected.gameId, selected.title),
                boxes: selected?.boxes.join(", "),
              })}
            </AlertDialog.Description>
            {actionError && (
              <p role="alert" className="text-sm text-destructive">
                {t("sandboxieNotices.actionError")}
              </p>
            )}
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                disabled={busy}
                onClick={() => {
                  if (selected) void act(selected, true);
                }}
              >
                {t("sandboxieNotices.confirm")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
