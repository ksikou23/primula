import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { answerBoxSync, useBoxSyncQuestion } from "./boxSync";
import { SnapshotTree } from "./SnapshotTree";

/** Asks which version of a box to start a game from when two PCs went on from the same one. */
export function BoxSyncDialog() {
  const { t } = useTranslation();
  const question = useBoxSyncQuestion();
  return (
    <AlertDialog.Root
      open={question !== null}
      onOpenChange={(open) => {
        if (!open) answerBoxSync(null);
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <AlertDialog.Title className="text-lg font-semibold">
            {t("games.boxSnapshots.syncTitle", { box: question?.sync.boxName })}
          </AlertDialog.Title>
          <AlertDialog.Description className="text-sm text-muted-foreground">
            {t("games.boxSnapshots.syncDescription")}
          </AlertDialog.Description>
          {question && (
            <div className="max-h-[50vh] overflow-y-auto">
              <SnapshotTree
                snapshots={question.sync.snapshots}
                current={question.sync.current.id}
                tags={(snapshot) => [
                  snapshot.id === question.sync.newer.id ? t("games.boxSnapshots.syncNewer") : null,
                  snapshot.id === question.sync.current.id ? t("games.boxSnapshots.syncCurrent") : null,
                ]}
                actions={() => null}
              />
            </div>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            <AlertDialog.Close render={<Button type="button" variant="outline" />}>
              {t("common.cancel")}
            </AlertDialog.Close>
            <Button type="button" variant="outline" onClick={() => answerBoxSync("current")}>
              {t("games.boxSnapshots.useCurrent")}
            </Button>
            <Button type="button" onClick={() => answerBoxSync("newer")}>
              {t("games.boxSnapshots.useNewer")}
            </Button>
          </div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
