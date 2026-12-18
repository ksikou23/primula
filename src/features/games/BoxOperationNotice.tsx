import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { dismissBoxOperation, runningMessage, useBoxOperationState } from "./boxOperation";
import { BoxSnapshotProgress } from "./boxSnapshotProgress";

/**
 * How an operation on a Sandboxie box goes, on the pages other than its box's, which show it
 * themselves: it goes on when its page is left.
 */
export function BoxOperationNotice() {
  const { t } = useTranslation();
  const { operation, viewed } = useBoxOperationState();
  if (!operation || viewed.includes(operation.boxName.toLowerCase())) return null;
  if (operation.status === "running")
    return (
      <div className="pt-4">
        <div className="space-y-1 rounded-lg border border-border bg-card p-3">
          <p className="text-sm text-muted-foreground">
            {t("games.boxSnapshots.notificationTitle", { box: operation.boxName })}
          </p>
          <BoxSnapshotProgress boxName={operation.boxName} message={t(runningMessage(operation.action))} />
        </div>
      </div>
    );
  if (operation.seen || !operation.message) return null;
  const failed = operation.status === "failed";
  return (
    <div className="pt-4">
      <div
        role={failed ? "alert" : "status"}
        className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-3 text-sm"
      >
        <div className="space-y-1">
          <p className="text-muted-foreground">
            {t("games.boxSnapshots.notificationTitle", { box: operation.boxName })}
          </p>
          <p className={failed ? "text-destructive" : undefined}>{t(operation.message)}</p>
        </div>
        <Button type="button" variant="outline" size="sm" onClick={dismissBoxOperation}>
          {t("common.close")}
        </Button>
      </div>
    </div>
  );
}
