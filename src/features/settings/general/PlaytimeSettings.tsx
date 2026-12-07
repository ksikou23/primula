import { useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setPlaytimeSettings, useSettingsSnapshot } from "@/settings";
import {
  defaultIdleTimeoutMinutes,
  formatIdleTimeout,
  idleGraceMinutes,
  idleTimeoutMinutes,
  type IdleHandling,
  type IdlePeriod,
  type PlaytimeSettings as Settings,
} from "@/features/playtime/playtime";
import { IdlePreview } from "./IdlePreview";
import { PlaytimeDisplaySettings } from "./PlaytimeDisplaySettings";

export function PlaytimeSettings() {
  const { t } = useTranslation();
  const { playtime: settings, saving: pending } = useSettingsSnapshot();
  const saving = Boolean(pending.playtime);
  const idleDetection = settings.idleDetection ?? false;
  const timeout = settings.idleTimeoutMinutes ?? defaultIdleTimeoutMinutes;
  const grace = Math.min(settings.idleGraceMinutes ?? 0, timeout);
  const handling = settings.idleHandling ?? "exclude";

  // Periods with a notice shown when the user turned the required review off, asking what to do with them.
  const [shownNotices, setShownNotices] = useState<number[] | null>(null);
  const [switching, setSwitching] = useState(false);
  const [acknowledgeError, setAcknowledgeError] = useState(false);

  async function changeSettings(next: Settings) {
    await setPlaytimeSettings(next);
  }

  async function changeReviewRequired(value: boolean) {
    if (value || !settings.idleReviewRequired) {
      await changeSettings({ ...settings, idleReviewRequired: value });
      return;
    }
    setSwitching(true);
    let shown: number[] = [];
    try {
      shown = (await invoke<IdlePeriod[]>("get_idle_periods", { date: null, gameId: null })).map(
        (period) => period.periodId,
      );
    } catch (error) {
      if (error !== "unsupported_platform") console.error("Failed to retrieve idle periods:", error);
    } finally {
      setSwitching(false);
    }
    if (shown.length === 0) {
      await changeSettings({ ...settings, idleReviewRequired: false });
      return;
    }
    setAcknowledgeError(false);
    setShownNotices(shown);
  }

  async function turnReviewOff(acknowledge: boolean) {
    setSwitching(true);
    try {
      const saved = await setPlaytimeSettings({ ...settings, idleReviewRequired: false });
      if (saved && acknowledge) await invoke("acknowledge_idle_periods", { periodIds: shownNotices ?? [] });
      setShownNotices(null);
    } catch (error) {
      console.error("Failed to acknowledge idle periods:", error);
      setAcknowledgeError(true);
    } finally {
      setSwitching(false);
    }
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("playtime.settingsTitle")}</h2>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="playtime-activeOnly" className="text-sm">
          {t("playtime.activeOnly")}
        </label>
        <Switch.Root
          id="playtime-activeOnly"
          checked={settings.activeOnly}
          disabled={saving}
          onCheckedChange={(value) => {
            void changeSettings({ ...settings, activeOnly: value });
          }}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="space-y-4">
        <div className="space-y-1">
          <div className="flex items-center justify-between gap-4">
            <label htmlFor="playtime-idleDetection" className="text-sm">
              {t("playtime.idleDetection")}
            </label>
            <Switch.Root
              id="playtime-idleDetection"
              aria-describedby="playtime-idleDetection-description"
              checked={idleDetection}
              disabled={saving}
              onCheckedChange={(value) => {
                void changeSettings({ ...settings, idleDetection: value, idleTimeoutMinutes: timeout });
              }}
              className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
            >
              <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
            </Switch.Root>
          </div>
          <p id="playtime-idleDetection-description" className="text-sm text-muted-foreground">
            {t("playtime.idleDetectionDescription")}
          </p>
        </div>
        {idleDetection && (
          <div
            role="group"
            aria-label={t("playtime.idleDetection")}
            className="ml-2 space-y-4 border-l-2 border-border pl-4"
          >
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-4">
                <label htmlFor="playtime-idleCountMouseMovement" className="text-sm">
                  {t("playtime.idleCountMouseMovement")}
                </label>
                <Switch.Root
                  id="playtime-idleCountMouseMovement"
                  aria-describedby="playtime-idleCountMouseMovement-description"
                  checked={settings.idleCountMouseMovement ?? false}
                  disabled={saving}
                  onCheckedChange={(value) => {
                    void changeSettings({ ...settings, idleCountMouseMovement: value });
                  }}
                  className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
                >
                  <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
                </Switch.Root>
              </div>
              <p id="playtime-idleCountMouseMovement-description" className="text-sm text-muted-foreground">
                {t("playtime.idleCountMouseMovementDescription")}
              </p>
            </div>
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-4">
                <label htmlFor="playtime-idleTimeout" className="text-sm">
                  {t("playtime.idleTimeout")}
                </label>
                <select
                  id="playtime-idleTimeout"
                  aria-describedby="playtime-idleTimeout-description"
                  value={timeout.toString()}
                  disabled={saving}
                  onChange={(event) => {
                    void changeSettings({ ...settings, idleTimeoutMinutes: Number(event.currentTarget.value) });
                  }}
                  className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
                >
                  {[...new Set([...idleTimeoutMinutes, timeout])]
                    .sort((left, right) => left - right)
                    .map((minutes) => (
                      <option key={minutes} value={minutes}>
                        {formatIdleTimeout(minutes, t)}
                      </option>
                    ))}
                </select>
              </div>
              <p id="playtime-idleTimeout-description" className="text-sm text-muted-foreground">
                {t("playtime.idleTimeoutDescription")}
              </p>
            </div>
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-4">
                <label htmlFor="playtime-idleGrace" className="text-sm">
                  {t("playtime.idleGrace")}
                </label>
                <select
                  id="playtime-idleGrace"
                  aria-describedby="playtime-idleGrace-description"
                  value={grace.toString()}
                  disabled={saving}
                  onChange={(event) => {
                    void changeSettings({ ...settings, idleGraceMinutes: Number(event.currentTarget.value) });
                  }}
                  className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
                >
                  {[...new Set([...idleGraceMinutes, grace])]
                    .filter((minutes) => minutes <= timeout)
                    .sort((left, right) => left - right)
                    .map((minutes) => (
                      <option key={minutes} value={minutes}>
                        {minutes === 0 ? t("playtime.idleGraceNone") : formatIdleTimeout(minutes, t)}
                      </option>
                    ))}
                </select>
              </div>
              <p id="playtime-idleGrace-description" className="text-sm text-muted-foreground">
                {t(handling === "include" ? "playtime.idleGraceIncludeDescription" : "playtime.idleGraceDescription")}
              </p>
            </div>
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-4">
                <label htmlFor="playtime-idleHandling" className="text-sm">
                  {t("playtime.idleHandling")}
                </label>
                <select
                  id="playtime-idleHandling"
                  aria-describedby="playtime-idleHandling-description"
                  value={handling}
                  disabled={saving}
                  onChange={(event) => {
                    void changeSettings({ ...settings, idleHandling: event.currentTarget.value as IdleHandling });
                  }}
                  className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
                >
                  <option value="exclude">{t("playtime.idleHandlingExclude")}</option>
                  <option value="include">{t("playtime.idleHandlingInclude")}</option>
                </select>
              </div>
              <p id="playtime-idleHandling-description" className="text-sm text-muted-foreground">
                {t(
                  handling === "include"
                    ? "playtime.idleHandlingIncludeDescription"
                    : "playtime.idleHandlingExcludeDescription",
                )}
              </p>
            </div>
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-4">
                <label htmlFor="playtime-idleReviewRequired" className="text-sm">
                  {t("playtime.idleReviewRequired")}
                </label>
                <Switch.Root
                  id="playtime-idleReviewRequired"
                  aria-describedby="playtime-idleReviewRequired-description"
                  checked={settings.idleReviewRequired ?? false}
                  disabled={saving || switching}
                  onCheckedChange={(value) => {
                    void changeReviewRequired(value);
                  }}
                  className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
                >
                  <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
                </Switch.Root>
              </div>
              <p id="playtime-idleReviewRequired-description" className="text-sm text-muted-foreground">
                {t(
                  settings.idleReviewRequired
                    ? "playtime.idleReviewRequiredOnDescription"
                    : "playtime.idleReviewRequiredOffDescription",
                )}
              </p>
            </div>
            <IdlePreview
              timeout={timeout}
              grace={grace}
              handling={handling}
              reviewRequired={settings.idleReviewRequired ?? false}
            />
          </div>
        )}
      </div>
      <PlaytimeDisplaySettings settings={settings} saving={saving} onChange={changeSettings} />
      <AlertDialog.Root
        open={shownNotices !== null}
        onOpenChange={(open) => {
          if (!open && !switching) setShownNotices(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("playtime.idleReviewOffTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("playtime.idleReviewOffDescription", { count: shownNotices?.length ?? 0 })}
            </AlertDialog.Description>
            {acknowledgeError && (
              <p role="alert" className="text-sm text-destructive">
                {t("playtime.idleReviewOffError")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button type="button" variant="outline" disabled={switching} onClick={() => setShownNotices(null)}>
                {t("common.cancel")}
              </Button>
              <Button type="button" variant="outline" disabled={switching} onClick={() => void turnReviewOff(false)}>
                {t("playtime.idleReviewOffKeep")}
              </Button>
              <Button type="button" disabled={switching} onClick={() => void turnReviewOff(true)}>
                {t("playtime.idleReviewOffAcknowledge")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
