import { useState } from "react";
import { Check, Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

/** A command to run on another PC, with a button that copies it. */
export function CopyableCommand({ command }: { command: string }) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<"" | "copied" | "error">("");

  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setStatus("copied");
    } catch (reason) {
      console.error("Failed to copy a command:", reason);
      setStatus("error");
    }
  }

  return (
    <div className="space-y-1">
      <div className="flex items-center gap-2 rounded-md border py-1 pr-1 pl-3">
        <code className="min-w-0 flex-1 overflow-x-auto font-mono text-sm whitespace-nowrap">{command}</code>
        <Button type="button" variant="outline" size="sm" onClick={() => void copy()}>
          {status === "copied" ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
          {t("remoteAdmin.copyCommand")}
        </Button>
      </div>
      {status === "copied" && (
        <p role="status" className="text-xs text-muted-foreground">
          {t("remoteAdmin.commandCopied")}
        </p>
      )}
      {status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.commandCopyError")}
        </p>
      )}
    </div>
  );
}
