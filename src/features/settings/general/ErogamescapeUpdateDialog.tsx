import { Dialog } from "@base-ui/react/dialog";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import {
  recoverErogamescapeUpdateStart,
  refreshErogamescapeUpdateStatus,
  useErogamescapeUpdate,
} from "./erogamescapeUpdate";

export function ErogamescapeUpdateDialog() {
  const { t } = useTranslation();
  const { update, ready, starting, statusError, startTimeout } = useErogamescapeUpdate();
  const showStatusError = useDelayedNotice(statusError);
  const open = !ready || starting || update.status === "running";

  return (
    <Dialog.Root open={open} onOpenChange={() => {}}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-[70] bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-[70] flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("erogamescape.update")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">
            {t(
              update.status === "running" && update.stage !== "preparing"
                ? `erogamescape.progress.${update.stage}`
                : "erogamescape.progress.preparing",
              { completed: update.completed, total: update.total },
            )}
          </Dialog.Description>
          {update.status === "running" && update.stage === "vndb" && update.vndbWaiting && (
            <p role="status" className="text-sm text-muted-foreground">
              {t("erogamescape.vndbWaiting")}
            </p>
          )}
          {showStatusError && (
            <>
              <p role="alert" className="text-sm text-destructive">
                {t("erogamescape.statusError")}
              </p>
              <Button type="button" variant="outline" onClick={() => void refreshErogamescapeUpdateStatus()}>
                {t("audio.retry")}
              </Button>
            </>
          )}
          {startTimeout && (
            <>
              <p role="alert" className="text-sm text-destructive">
                {t("erogamescape.startTimeout")}
              </p>
              <Button type="button" variant="outline" onClick={() => void recoverErogamescapeUpdateStart()}>
                {t("audio.retry")}
              </Button>
            </>
          )}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
