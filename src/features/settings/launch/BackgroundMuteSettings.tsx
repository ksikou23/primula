import { useEffect, useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Input } from "@/components/ui/input";
import { trackSettingsSave, useSettingsSnapshot } from "@/settings";

type Settings = {
  enabled: boolean;
  delaySeconds: number;
};

export function BackgroundMuteSettings() {
  const { t } = useTranslation();
  const enabledId = useId();
  const delayId = useId();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<"load" | "delay" | null>(null);
  const { saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.backgroundMute);

  useEffect(() => {
    if (saving) return;
    let cancelled = false;
    invoke<Settings>("get_background_mute_settings")
      .then((value) => {
        if (!cancelled) {
          setSettings(value);
          setError(null);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load background mute settings:", error);
          setError("load");
        }
      });
    return () => {
      cancelled = true;
    };
  }, [saving]);

  async function changeSettings(next: Settings) {
    setError(null);
    if (await trackSettingsSave(
      "backgroundMute",
      () => invoke("set_background_mute_settings", { settings: next }),
      "settings.launch.backgroundMute.saveError",
    )) {
      setSettings(next);
    }
  }

  function changeDelay(value: string) {
    const delaySeconds = Number(value);
    if (
      value === ""
      || !Number.isInteger(delaySeconds)
      || delaySeconds < 0
      || delaySeconds > 60
    ) {
      setError("delay");
      return;
    }
    if (settings) {
      void changeSettings({ ...settings, delaySeconds });
    }
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={enabledId} className="text-base font-semibold">
            {t("settings.launch.backgroundMute.title")}
          </label>
          <p className="text-sm text-muted-foreground">
            {t("settings.launch.backgroundMute.description")}
          </p>
        </div>
        <Switch.Root
          id={enabledId}
          checked={settings?.enabled ?? false}
          disabled={settings === null || saving}
          onCheckedChange={(enabled) => {
            if (settings) void changeSettings({ ...settings, enabled });
          }}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="space-y-1">
        <div className="flex items-center justify-between gap-4">
          <label htmlFor={delayId} className="text-sm">
            {t("settings.launch.backgroundMute.delay")}
          </label>
          <div className="flex shrink-0 items-center gap-2">
            <Input
              id={delayId}
              type="number"
              min={0}
              max={60}
              step={1}
              value={settings?.delaySeconds ?? 5}
              disabled={settings === null || saving}
              aria-invalid={error === "delay"}
              onChange={(event) => changeDelay(event.currentTarget.value)}
              className="w-24"
            />
            <span className="text-sm text-muted-foreground">
              {t("settings.launch.backgroundMute.seconds")}
            </span>
          </div>
        </div>
        <p className="text-sm text-muted-foreground">
          {t("settings.launch.backgroundMute.delayDescription")}
        </p>
      </div>
      {error === "load" && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.backgroundMute.loadError")}
        </p>
      )}
      {error === "delay" && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.backgroundMute.invalidDelay")}
        </p>
      )}
    </section>
  );
}
