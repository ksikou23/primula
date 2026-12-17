import { Dialog } from "@base-ui/react/dialog";
import { Check, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import {
  recoverErogamescapeUpdateStart,
  refreshErogamescapeUpdateStatus,
  UPDATE_TARGETS,
  useErogamescapeUpdate,
} from "./erogamescapeUpdate";

function UpdateSteps() {
  const { t } = useTranslation();
  const { update } = useErogamescapeUpdate();
  // Until the update runs, the status is still that of the previous one.
  const current =
    update.status === "running" && update.stage !== "preparing" ? UPDATE_TARGETS.indexOf(update.stage) : -1;

  return (
    <ol className="space-y-3 text-sm">
      {UPDATE_TARGETS.map((target, index) => {
        const counts = index < current ? update.results[target] : undefined;
        const failed = counts !== undefined && counts.failed + counts.unprocessed > 0;
        const completed = counts && counts.found + counts.missing + counts.invalid + counts.failed;
        const progress =
          index === current
            ? { completed: update.completed, total: update.total }
            : counts && { completed, total: completed! + counts.unprocessed };
        return (
          <li
            key={target}
            aria-current={index === current ? "step" : undefined}
            className={`flex items-center gap-3 ${index === current ? "font-medium" : "text-muted-foreground"}`}
          >
            <span
              className={`flex size-6 shrink-0 items-center justify-center rounded-full border text-xs ${
                failed
                  ? "border-destructive text-destructive"
                  : index <= current
                    ? "border-primary bg-primary text-primary-foreground"
                    : "border-input"
              }`}
            >
              {index >= current ? (
                index + 1
              ) : failed ? (
                <X role="img" aria-label={t("erogamescape.updateStep.failed")} className="size-4" />
              ) : (
                <Check role="img" aria-label={t("erogamescape.updateStep.done")} className="size-4" />
              )}
            </span>
            <span className="min-w-0 flex-1">{t(`erogamescape.updateTarget.${target}`)}</span>
            {progress && <span className="shrink-0 tabular-nums">{t("erogamescape.progress.count", progress)}</span>}
          </li>
        );
      })}
    </ol>
  );
}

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
                ? "erogamescape.updateStatus.running"
                : "erogamescape.progress.preparing",
            )}
          </Dialog.Description>
          {(starting || update.status === "running") && <UpdateSteps />}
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
