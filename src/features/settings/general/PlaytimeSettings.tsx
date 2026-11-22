import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { trackSettingsSave, useSettingsSnapshot } from "@/settings";
import type { PlaytimeSettings as Settings } from "@/features/playtime/playtime";
import { PlaytimeDisplaySettings } from "./PlaytimeDisplaySettings";

export function PlaytimeSettings() {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<"load" | null>(null);
  const { saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.playtime);

  useEffect(() => {
    if (saving) return;
    let cancelled = false;
    invoke<Settings>("get_playtime_settings")
      .then((value) => {
        if (!cancelled) {
          setSettings(value);
          setError(null);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load playtime settings:", error);
          setError("load");
        }
      });
    return () => { cancelled = true; };
  }, [saving]);

  async function changeSettings(next: Settings) {
    setError(null);
    if (await trackSettingsSave(
      "playtime",
      () => invoke("set_playtime_settings", { settings: next }),
      "playtime.saveSettingsError",
    )) {
      setSettings(next);
    }
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("playtime.settingsTitle")}</h2>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="playtime-activeOnly" className="text-sm">{t("playtime.activeOnly")}</label>
        <Switch.Root
          id="playtime-activeOnly"
          checked={settings?.activeOnly ?? false}
          disabled={settings === null || saving}
          onCheckedChange={(value) => {
            if (settings) void changeSettings({ ...settings, activeOnly: value });
          }}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <PlaytimeDisplaySettings settings={settings} saving={saving} onChange={changeSettings} />
      {error && <p role="alert" className="text-sm text-destructive">{t("playtime.loadSettingsError")}</p>}
    </section>
  );
}
