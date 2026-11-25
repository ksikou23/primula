import { useId, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { refreshTrayEnabled, setTrayEnabled, useSettingsSnapshot } from "@/settings";

export function TraySettings() {
  const { t } = useTranslation();
  const id = useId();
  const [reloading, setReloading] = useState(false);
  const { trayEnabled: enabled, saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.tray);

  async function reload() {
    setReloading(true);
    try {
      await refreshTrayEnabled();
    } finally {
      setReloading(false);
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
          onCheckedChange={(value) => void setTrayEnabled(value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {enabled === null && (
        <div role="alert" className="space-y-2 text-sm text-destructive">
          <p>{t("settings.general.tray.loadError")}</p>
          <Button type="button" variant="outline" size="sm" disabled={saving || reloading}
            onClick={() => void reload()}>{t("audio.retry")}</Button>
        </div>
      )}
    </section>
  );
}
