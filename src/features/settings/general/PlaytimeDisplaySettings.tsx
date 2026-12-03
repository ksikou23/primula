import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { displayFormats, formatPlaytime, type PlaytimeSettings } from "@/features/playtime/playtime";

type Props = {
  settings: PlaytimeSettings | null;
  saving: boolean;
  onChange: (settings: PlaytimeSettings) => Promise<void>;
};

export function PlaytimeDisplaySettings({ settings, saving, onChange }: Props) {
  const { t } = useTranslation();

  return (
    <section
      aria-labelledby="playtime-display-settings-title"
      className="space-y-3 rounded-lg border border-border p-4"
    >
      <h3 id="playtime-display-settings-title" className="text-sm font-semibold">
        {t("playtime.displaySettingsTitle")}
      </h3>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="playtime-displayDays" className="text-sm">
          {t("playtime.displayDays")}
        </label>
        <Switch.Root
          id="playtime-displayDays"
          checked={settings?.displayDays ?? false}
          disabled={settings === null || saving}
          onCheckedChange={(value) => {
            if (settings) void onChange({ ...settings, displayDays: value });
          }}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="playtime-displayFormat" className="text-sm">
          {t("playtime.displayFormat")}
        </label>
        <select
          id="playtime-displayFormat"
          value={settings?.displayFormat ?? ""}
          disabled={settings === null || saving}
          onChange={(event) => {
            const format = displayFormats.find((value) => value === event.currentTarget.value);
            if (settings && format) void onChange({ ...settings, displayFormat: format });
          }}
          className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
        >
          {settings === null && (
            <option value="" disabled>
              {t("playtime.loading")}
            </option>
          )}
          {displayFormats.map((format) => (
            <option key={format} value={format}>
              {t(`playtime.format.${format}`)}
            </option>
          ))}
        </select>
      </div>
      {settings && (
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-sm text-muted-foreground tabular-nums" aria-live="polite">
          <span>{t("playtime.formatExamples")}</span>
          {[300, 43500, 92040].map((seconds) => (
            <span key={seconds}>{formatPlaytime(seconds, settings, t)}</span>
          ))}
        </div>
      )}
    </section>
  );
}
