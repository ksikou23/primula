import { useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setUiSetting, useSettingsSnapshot } from "@/settings";

/** The window part of the tray and startup settings. */
export function WindowSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();
  const [resetting, setResetting] = useState(false);
  const [resetError, setResetError] = useState(false);

  async function reset() {
    setResetting(true);
    setResetError(false);
    try {
      await invoke("reset_window");
    } catch (reason) {
      console.error("Failed to reset the window:", reason);
      setResetError(true);
    } finally {
      setResetting(false);
    }
  }

  return (
    <div className="space-y-3 border-t border-border pt-4">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor="remember-window" className="text-base font-semibold">
            {t("settings.general.window.remember")}
          </label>
          <p id="remember-window-description" className="text-sm text-muted-foreground">
            {t("settings.general.window.rememberDescription")}
          </p>
        </div>
        <Switch.Root
          id="remember-window"
          aria-describedby="remember-window-description"
          checked={values.rememberWindow}
          disabled={Boolean(saving.rememberWindow)}
          onCheckedChange={(value) => void setUiSetting("rememberWindow", value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <Button type="button" variant="outline" disabled={resetting} onClick={() => void reset()}>
        {t("settings.general.window.reset")}
      </Button>
      {resetError && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.general.window.resetError")}
        </p>
      )}
    </div>
  );
}
