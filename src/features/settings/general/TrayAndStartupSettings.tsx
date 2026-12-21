import { useId, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { Select } from "@base-ui/react/select";
import { ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  refreshTrayEnabled,
  refreshWindowsStartup,
  setTrayEnabled,
  setUiSetting,
  setWindowsStartupEnabled,
  useSettingsSnapshot,
} from "@/settings";
import { WindowSettings } from "./WindowSettings";

export function TrayAndStartupSettings() {
  const { t } = useTranslation();
  const id = useId();
  const startupBehaviorId = useId();
  const [reloading, setReloading] = useState(false);
  const [reloadingStartup, setReloadingStartup] = useState(false);
  const { trayEnabled: enabled, windowsStartup, values, saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.tray);
  const startupSaving = Boolean(pending.windowsStartup);
  const startupBehaviorSaving = Boolean(pending.startupBehavior);
  const startupEnabled = windowsStartup.enabled;
  const startupBehavior = enabled ? values.startupBehavior : "showWindow";

  async function reload() {
    setReloading(true);
    try {
      await refreshTrayEnabled();
    } finally {
      setReloading(false);
    }
  }

  async function reloadStartup() {
    setReloadingStartup(true);
    try {
      await refreshWindowsStartup();
    } finally {
      setReloadingStartup(false);
    }
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={id} className="text-base font-semibold">
            {t("settings.general.tray.title")}
          </label>
          <p className="whitespace-pre-line text-sm text-muted-foreground">{t("settings.general.tray.description")}</p>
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
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={saving || reloading}
            onClick={() => void reload()}
          >
            {t("audio.retry")}
          </Button>
        </div>
      )}
      {windowsStartup.available && (
        <>
          <div className="flex items-center justify-between gap-4 border-t border-border pt-4">
            <div className="space-y-1">
              <label htmlFor={`${id}-startup`} className="text-base font-semibold">
                {t("settings.general.tray.startupTitle")}
              </label>
              <p className="whitespace-pre-line text-sm text-muted-foreground">
                {t("settings.general.tray.startupDescription")}
              </p>
            </div>
            <Switch.Root
              id={`${id}-startup`}
              checked={startupEnabled ?? false}
              disabled={startupEnabled === null || startupSaving}
              onCheckedChange={(value) => void setWindowsStartupEnabled(value)}
              className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
            >
              <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
            </Switch.Root>
          </div>
          {startupEnabled === null && (
            <div role="alert" className="space-y-2 text-sm text-destructive">
              <p>{t("settings.general.tray.startupLoadError")}</p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={startupSaving || reloadingStartup}
                onClick={() => void reloadStartup()}
              >
                {t("audio.retry")}
              </Button>
            </div>
          )}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 space-y-1">
              <label htmlFor={startupBehaviorId} className="text-sm font-medium">
                {t("settings.general.tray.startupBehaviorTitle")}
              </label>
              <p className="text-sm text-muted-foreground">{t("settings.general.tray.startupBehaviorDescription")}</p>
            </div>
            <Select.Root
              value={startupBehavior}
              onValueChange={(value) => {
                if (value === "showWindow" || value === "startInTray") {
                  void setUiSetting("startupBehavior", value, "settings.general.tray.startupBehaviorSaveError");
                }
              }}
            >
              <Select.Trigger
                id={startupBehaviorId}
                disabled={startupBehaviorSaving}
                className="flex h-10 min-w-48 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
              >
                <Select.Value>{t(`settings.general.tray.startupBehavior.${startupBehavior}`)}</Select.Value>
                <Select.Icon>
                  <ChevronDown aria-hidden="true" className="size-4" />
                </Select.Icon>
              </Select.Trigger>
              <Select.Portal>
                <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
                  <Select.Popup className="min-w-48 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                    <Select.Item
                      value="showWindow"
                      className="cursor-default rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent"
                    >
                      <Select.ItemText>{t("settings.general.tray.startupBehavior.showWindow")}</Select.ItemText>
                    </Select.Item>
                    <Select.Item
                      value="startInTray"
                      disabled={!enabled}
                      className="cursor-default rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent data-disabled:opacity-50"
                    >
                      <Select.ItemText>{t("settings.general.tray.startupBehavior.startInTray")}</Select.ItemText>
                    </Select.Item>
                  </Select.Popup>
                </Select.Positioner>
              </Select.Portal>
            </Select.Root>
          </div>
        </>
      )}
      <WindowSettings />
    </section>
  );
}
