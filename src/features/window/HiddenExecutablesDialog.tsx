import { useId, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Eye } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

type NewExecutableError = "empty" | "invalid" | "duplicate" | null;

type HiddenExecutablesDialogProps = {
  names: string[];
  loadFailed: boolean;
  saveFailed: boolean;
  isHidden: (exeName: string) => boolean;
  onAdd: (exeName: string) => boolean;
  onShow: (exeName: string) => void;
  onReset: () => void;
};

export function HiddenExecutablesDialog({
  names,
  loadFailed,
  saveFailed,
  isHidden,
  onAdd,
  onShow,
  onReset,
}: HiddenExecutablesDialogProps) {
  const { t } = useTranslation();
  const newExecutableErrorId = useId();
  const [newExecutable, setNewExecutable] = useState("");
  const [newExecutableError, setNewExecutableError] =
    useState<NewExecutableError>(null);
  const [resetDialogOpen, setResetDialogOpen] = useState(false);

  function addHiddenExecutable() {
    const exeName = newExecutable.trim();
    if (!exeName) {
      setNewExecutableError("empty");
      return;
    }
    if (/[\\/:*?"<>|\x00-\x1f]/.test(exeName)) {
      setNewExecutableError("invalid");
      return;
    }
    if (isHidden(exeName)) {
      setNewExecutableError("duplicate");
      return;
    }
    if (onAdd(exeName)) {
      setNewExecutable("");
      setNewExecutableError(null);
    }
  }

  return (
    <Dialog.Root>
      <Dialog.Trigger
        render={<Button type="button" variant="outline" />}
      >
        {t("home.hiddenExecutables")}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">
            {t("home.hiddenExecutables")}
          </Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">
            {t("home.hiddenExecutablesCaseInsensitive")}
          </Dialog.Description>
          {loadFailed && (
            <p role="alert" className="text-sm text-destructive">
              {t("home.loadHiddenExecutablesError")}
            </p>
          )}
          {saveFailed && (
            <p role="alert" className="text-sm text-destructive">
              {t("home.saveHiddenExecutablesError")}
            </p>
          )}
          {names.length > 0 ? (
            <ul className="min-h-0 space-y-2 overflow-y-auto">
              {names.map((exeName, index) => (
                <li
                  key={`${exeName}-${index}`}
                  className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-4 text-card-foreground"
                >
                  <p className="break-all text-sm">{exeName}</p>
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => onShow(exeName)}
                    aria-label={t("home.showExecutable", { exeName })}
                    className="shrink-0"
                  >
                    <Eye aria-hidden="true" />
                    {t("home.show")}
                  </Button>
                </li>
              ))}
            </ul>
          ) : !loadFailed ? (
            <p className="text-sm text-muted-foreground">
              {t("home.noHiddenExecutables")}
            </p>
          ) : null}
          <form
            className="space-y-2"
            onSubmit={(event) => {
              event.preventDefault();
              addHiddenExecutable();
            }}
          >
            <div className="flex items-center gap-2">
              <Input
                aria-label={t("home.executableName")}
                value={newExecutable}
                onChange={(event) => {
                  setNewExecutable(event.currentTarget.value);
                  setNewExecutableError(null);
                }}
                placeholder={t("home.executableNamePlaceholder")}
                disabled={loadFailed}
                aria-invalid={newExecutableError !== null}
                aria-describedby={
                  newExecutableError ? newExecutableErrorId : undefined
                }
              />
              <Button type="submit" disabled={loadFailed}>
                {t("home.addExecutable")}
              </Button>
            </div>
            {newExecutableError !== null && (
              <p
                id={newExecutableErrorId}
                role="alert"
                className="text-sm text-destructive"
              >
                {t(
                  newExecutableError === "empty"
                    ? "home.emptyExecutableName"
                    : newExecutableError === "invalid"
                      ? "home.invalidExecutableName"
                      : "home.duplicateExecutableName"
                )}
              </p>
            )}
          </form>
          <div className="flex flex-wrap justify-end gap-2">
            <AlertDialog.Root
              open={resetDialogOpen}
              onOpenChange={setResetDialogOpen}
            >
              <AlertDialog.Trigger
                render={<Button type="button" variant="outline" />}
              >
                {t("home.resetHiddenExecutables")}
              </AlertDialog.Trigger>
              <AlertDialog.Portal>
                <AlertDialog.Backdrop className="fixed inset-0 z-[60] bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
                <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-[60] flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
                  <AlertDialog.Title className="text-lg font-semibold">
                    {t("home.resetHiddenExecutables")}
                  </AlertDialog.Title>
                  <AlertDialog.Description className="text-sm text-muted-foreground">
                    {t("home.resetHiddenExecutablesConfirmation")}
                  </AlertDialog.Description>
                  <div className="flex flex-wrap justify-end gap-2">
                    <AlertDialog.Close
                      render={<Button type="button" variant="outline" />}
                    >
                      {t("common.cancel")}
                    </AlertDialog.Close>
                    <Button
                      type="button"
                      variant="destructive"
                      onClick={() => {
                        onReset();
                        setResetDialogOpen(false);
                      }}
                    >
                      {t("home.resetHiddenExecutables")}
                    </Button>
                  </div>
                </AlertDialog.Popup>
              </AlertDialog.Portal>
            </AlertDialog.Root>
            <Dialog.Close
              render={<Button type="button" variant="outline" />}
            >
              {t("common.close")}
            </Dialog.Close>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
