import { useEffect, useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";

export function TraySettings() {
  const { t } = useTranslation();
  const id = useId();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<"load" | "save" | null>(null);

  useEffect(() => {
    let cancelled = false;
    invoke<boolean>("get_tray_enabled")
      .then((value) => {
        if (!cancelled) {
          setEnabled(value);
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
  }, []);

  async function changeEnabled(value: boolean) {
    setSaving(true);
    setError(null);
    try {
      await invoke("set_tray_enabled", { enabled: value });
      setEnabled(value);
    } catch (error) {
      console.error("Failed to save tray settings:", error);
      setError("save");
      try {
        setEnabled(await invoke<boolean>("get_tray_enabled"));
      } catch (loadError) {
        console.error("Failed to reload tray settings:", loadError);
        setEnabled(null);
      }
    } finally {
      setSaving(false);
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
          {t(error === "load" ? "settings.general.tray.loadError" : "settings.general.tray.saveError")}
        </p>
      )}
    </section>
  );
}
