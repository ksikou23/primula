import { useId, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Input } from "@/components/ui/input";
import { setBackgroundMuteSettings, useSettingsSnapshot, type BackgroundMuteSettings as Settings } from "@/settings";

export function BackgroundMuteSettings() {
  const { t } = useTranslation();
  const enabledId = useId();
  const delayId = useId();
  const skipStreamingId = useId();
  const [error, setError] = useState<"delay" | null>(null);
  const { backgroundMute: settings, saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.backgroundMute);

  async function changeSettings(next: Settings) {
    setError(null);
    await setBackgroundMuteSettings(next);
  }

  function changeDelay(value: string) {
    const delaySeconds = Number(value);
    if (value === "" || !Number.isInteger(delaySeconds) || delaySeconds < 0 || delaySeconds > 60) {
      setError("delay");
      return;
    }
    void changeSettings({ ...settings, delaySeconds });
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={enabledId} className="text-base font-semibold">
            {t("settings.launch.backgroundMute.title")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.backgroundMute.description")}</p>
        </div>
        <Switch.Root
          id={enabledId}
          checked={settings.enabled}
          disabled={saving}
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
              value={settings.delaySeconds}
              disabled={saving}
              aria-invalid={error === "delay"}
              onChange={(event) => changeDelay(event.currentTarget.value)}
              className="w-24"
            />
            <span className="text-sm text-muted-foreground">{t("settings.launch.backgroundMute.seconds")}</span>
          </div>
        </div>
        <p className="text-sm text-muted-foreground">{t("settings.launch.backgroundMute.delayDescription")}</p>
      </div>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={skipStreamingId} className="text-sm">
            {t("settings.launch.backgroundMute.skipStreamingGames")}
          </label>
          <p className="text-sm text-muted-foreground">
            {t("settings.launch.backgroundMute.skipStreamingGamesDescription")}
          </p>
        </div>
        <Switch.Root
          id={skipStreamingId}
          checked={settings.skipStreamingGames}
          disabled={saving}
          onCheckedChange={(skipStreamingGames) => void changeSettings({ ...settings, skipStreamingGames })}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {error === "delay" && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.backgroundMute.invalidDelay")}
        </p>
      )}
    </section>
  );
}
