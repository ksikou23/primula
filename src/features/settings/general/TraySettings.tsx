import { useEffect, useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { trackSettingsSave, useSettingsSnapshot } from "@/settings";

export function TraySettings() {
  const { t } = useTranslation();
  const id = useId();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [error, setError] = useState<"load" | null>(null);
  const { saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.tray);

  useEffect(() => {
    if (saving) return;
    let cancelled = false;
    invoke<boolean>("get_tray_enabled")
      .then((value) => {
        if (!cancelled) {
          setEnabled(value);
          setError(null);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load tray settings:", error);
          setError("load");
        }
      });
    return () => {
      cancelled = true;
    };
  }, [saving]);

  async function changeEnabled(value: boolean) {
    setError(null);
    const saved = await trackSettingsSave(
      "tray",
      () => invoke("set_tray_enabled", { enabled: value }),
      "settings.general.tray.saveError",
    );
    if (saved) {
      setEnabled(value);
    }
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={id} className="text-base font-semibold">
            {t("settings.general.tray.title")}
          </label>
          <p className="whitespace-pre-line text-sm text-muted-foreground">
            {t("settings.general.tray.description")}
          </p>
        </div>
        <Switch.Root
          id={id}
          checked={enabled ?? false}
          disabled={enabled === null || saving}
          onCheckedChange={(value) => void changeEnabled(value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.general.tray.loadError")}
        </p>
      )}
    </section>
  );
}
