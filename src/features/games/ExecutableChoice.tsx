import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { boxInstallErrorKey, type InstalledExecutable } from "./boxInstall";

/** The executables in a box to choose the game from, each of which can be tried out first. */
export function ExecutableChoice({
  executables,
  chosen,
  current,
  disabled,
  onChoose,
  onTry,
}: {
  executables: readonly InstalledExecutable[];
  chosen: string | null;
  /** Where the programs in the box see the executable the game has now. */
  current?: string;
  disabled: boolean;
  onChoose: (executable: InstalledExecutable) => void;
  onTry: (path: string) => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const [trying, setTrying] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function tryOut() {
    if (chosen === null) return;
    setTrying(true);
    setError(null);
    try {
      await onTry(chosen);
    } catch (reason) {
      console.error("Failed to try out an executable in a box:", reason);
      setError(boxInstallErrorKey(reason));
    } finally {
      setTrying(false);
    }
  }

  return (
    <div className="space-y-2">
      <fieldset disabled={disabled}>
        <legend className="mb-1 text-sm font-medium">{t("games.boxInstall.choose")}</legend>
        <div className="max-h-[35vh] overflow-y-auto">
          {executables.map((executable) => {
            const isCurrent = executable.virtualPath.toLowerCase() === current?.toLowerCase();
            return (
              <label
                key={executable.executablePath}
                className="flex items-start gap-2 rounded-md p-2 text-sm hover:bg-muted"
              >
                <input
                  type="radio"
                  name="box-executable"
                  className="mt-0.5 size-4 shrink-0 accent-primary"
                  checked={executable.executablePath === chosen}
                  onChange={() => {
                    setError(null);
                    onChoose(executable);
                  }}
                />
                <span className="min-w-0">
                  <span className="font-medium break-all">
                    {executable.virtualPath.slice(executable.virtualPath.lastIndexOf("\\") + 1)}
                  </span>
                  {(isCurrent || executable.likely) && (
                    <span className="ml-2 rounded border border-border px-1 text-xs text-muted-foreground">
                      {t(isCurrent ? "games.boxInstall.current" : "games.boxInstall.likely")}
                    </span>
                  )}
                  <span className="block text-xs break-all text-muted-foreground">{executable.virtualPath}</span>
                </span>
              </label>
            );
          })}
        </div>
      </fieldset>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={disabled || trying || chosen === null}
          onClick={() => void tryOut()}
        >
          {t("games.boxInstall.try")}
        </Button>
        <span className="text-sm text-muted-foreground">{t("games.boxInstall.tryHint")}</span>
      </div>
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
    </div>
  );
}
