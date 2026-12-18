import { AlertDialog } from "@base-ui/react/alert-dialog";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { answerFirstVersion, useFirstVersionQuestion } from "./firstVersion";

/** Asks whether to save the box of a newly registered Sandboxie game automatically. */
export function FirstVersionDialog() {
  const { t } = useTranslation();
  const question = useFirstVersionQuestion();
  return (
    <AlertDialog.Root
      open={question !== null}
      onOpenChange={(open) => {
        if (!open) answerFirstVersion(false);
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <AlertDialog.Title className="text-lg font-semibold">
            {t("games.boxSnapshots.firstVersionTitle", { box: question?.boxName })}
          </AlertDialog.Title>
          <AlertDialog.Description className="text-sm text-muted-foreground">
            {t("games.boxSnapshots.firstVersionDescription")}
          </AlertDialog.Description>
          <div className="flex justify-end gap-2">
            <AlertDialog.Close render={<Button type="button" variant="outline" />}>
              {t("games.boxSnapshots.firstVersionSkip")}
            </AlertDialog.Close>
            <Button type="button" onClick={() => answerFirstVersion(true)}>
              {t("games.boxSnapshots.firstVersionSave")}
            </Button>
          </div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
