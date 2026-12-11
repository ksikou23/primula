import { useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setUiSetting, useSettingsSnapshot } from "@/settings";

export function DetectionSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("settings.general.detection.title")}</h2>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor="detect-games" className="text-sm">
            {t("settings.general.detection.enabled")}
          </label>
          <p id="detect-games-description" className="text-sm text-muted-foreground">
            {t("settings.general.detection.description")}
          </p>
        </div>
        <Switch.Root
          id="detect-games"
          aria-describedby="detect-games-description"
          checked={values.detectGames}
          disabled={Boolean(saving.detectGames)}
          onCheckedChange={(value) => void setUiSetting("detectGames", value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <ExclusionsDialog />
    </section>
  );
}

/** The executables the user rejected or deleted, which are not detected until allowed again here. */
function ExclusionsDialog() {
  const { t } = useTranslation();
  const [paths, setPaths] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"load" | "save" | null>(null);

  async function load() {
    setPaths(null);
    setError(null);
    try {
      setPaths(await invoke<string[]>("list_detection_exclusions"));
    } catch (reason) {
      console.error("Failed to load detection exclusions:", reason);
      setError("load");
    }
  }

  async function allow(path: string) {
    setBusy(true);
    setError(null);
    try {
      await invoke("remove_detection_exclusion", { path });
      setPaths((current) => current?.filter((existing) => existing !== path) ?? null);
    } catch (reason) {
      console.error("Failed to remove a detection exclusion:", reason);
      setError("save");
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog.Root
      onOpenChange={(open) => {
        if (open) void load();
      }}
    >
      <Dialog.Trigger render={<Button type="button" variant="outline" />}>
        {t("settings.general.detection.exclusions")}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("settings.general.detection.exclusions")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">
            {t("settings.general.detection.exclusionsDescription")}
          </Dialog.Description>
          {paths?.length === 0 && (
            <p className="text-sm text-muted-foreground">{t("settings.general.detection.noExclusions")}</p>
          )}
          {paths !== null && paths.length > 0 && (
            <ul className="min-h-0 space-y-2 overflow-y-auto">
              {paths.map((path) => (
                <li
                  key={path}
                  className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-4 text-card-foreground"
                >
                  <p className="text-sm break-all">{path}</p>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={busy}
                    onClick={() => void allow(path)}
                    aria-label={t("settings.general.detection.allowLabel", { path })}
                    className="shrink-0"
                  >
                    {t("settings.general.detection.allow")}
                  </Button>
                </li>
              ))}
            </ul>
          )}
          {error !== null && (
            <p role="alert" className="text-sm text-destructive">
              {t(`settings.general.detection.${error}Error`)}
            </p>
          )}
          <div className="flex justify-end">
            <Dialog.Close render={<Button type="button" variant="outline" />}>{t("common.close")}</Dialog.Close>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
