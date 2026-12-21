import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

/** The name of the shortcut just created, or the message why it could not be. */
export type ShortcutResult = { created: string } | { errorKey: string };

/** Creates a shortcut on the desktop with the command, which answers with its path. */
export async function createShortcut(command: string, args: Record<string, unknown>): Promise<ShortcutResult> {
  try {
    const path = await invoke<string>(command, args);
    return { created: path.slice(path.lastIndexOf("\\") + 1) };
  } catch (error) {
    console.error("Failed to create a game shortcut:", error);
    return { errorKey: error === "not_found" ? "games.launchNotFound" : "games.shortcut.createError" };
  }
}

export function ShortcutResultDialog({ result, onClose }: { result: ShortcutResult | null; onClose: () => void }) {
  const { t } = useTranslation();
  return (
    <AlertDialog.Root
      open={result !== null}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <AlertDialog.Title className="text-lg font-semibold">{t("games.shortcut.create")}</AlertDialog.Title>
          <AlertDialog.Description
            className={`break-words text-sm ${result && "errorKey" in result ? "text-destructive" : "text-muted-foreground"}`}
          >
            {result &&
              ("created" in result ? t("games.shortcut.created", { name: result.created }) : t(result.errorKey))}
          </AlertDialog.Description>
          <div className="flex justify-end">
            <AlertDialog.Close render={<Button type="button" variant="outline" />}>
              {t("common.close")}
            </AlertDialog.Close>
          </div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
