import { useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import type { LinkInfo } from "./erogamescapeResults";

export function ErogamescapeUnlink({
  gameId,
  linkedId,
  title,
  disabled,
  destructive,
  onStart,
  onSettled,
}: {
  gameId: string;
  linkedId: number;
  title: string;
  disabled?: boolean;
  destructive?: boolean;
  onStart: (id: number) => void;
  onSettled: (info: LinkInfo | null, failed: boolean) => void;
}) {
  const { t } = useTranslation();
  const [target, setTarget] = useState<{ id: number; title: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);

  async function unlink() {
    if (!target || busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    onStart(target.id);
    let failed = false;
    try {
      await trackErogamescapeOperation(() =>
        invoke("unlink_erogamescape", {
          gameId,
          expectedId: target.id,
        }),
      );
    } catch (error) {
      console.error("Failed to unlink ErogameScape:", error);
      failed = true;
    }

    let info: LinkInfo | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      info = await Promise.race([
        invoke<LinkInfo>("get_erogamescape_link", { gameId }),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error("ErogameScape link request timed out")), 10_000);
        }),
      ]);
      if (info.linkedId !== null) failed = true;
    } catch (error) {
      console.error("Failed to verify ErogameScape link:", error);
      failed = true;
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }

    onSettled(info, failed);
    busyRef.current = false;
    setBusy(false);
    setTarget(null);
  }

  return (
    <>
      <Button
        type="button"
        variant={destructive ? "destructive" : "outline"}
        disabled={disabled}
        onClick={() => setTarget({ id: linkedId, title })}
      >
        {t("erogamescape.unlink")}
      </Button>
      <AlertDialog.Root
        open={target !== null}
        onOpenChange={(open) => {
          if (!open && !busyRef.current) setTarget(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-[60] bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-[60] flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t("erogamescape.unlinkConfirmationTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="break-words text-sm text-muted-foreground">
              {t("erogamescape.unlinkConfirmation", { title: target?.title ?? "" })}
            </AlertDialog.Description>
            <div className="flex flex-wrap justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button type="button" variant="destructive" disabled={busy} onClick={() => void unlink()}>
                {t("erogamescape.unlink")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
