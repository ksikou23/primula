import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setUiSetting, useSettingsSnapshot } from "@/settings";
import { startErogamescapeUpdate, useErogamescapeUpdate } from "./erogamescapeUpdate";

export function ErogamescapeSettings() {
  const { t } = useTranslation();
  const { update, ready, starting, pending, startError } = useErogamescapeUpdate();
  const { values, saving } = useSettingsSnapshot();

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">ErogameScape</h2>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="erogamescape-registration" className="text-sm">{t("erogamescape.onRegistration")}</label>
        <Switch.Root id="erogamescape-registration" checked={values.erogamescapeOnRegistration} disabled={Boolean(saving.erogamescapeOnRegistration)}
          onCheckedChange={(value) => void setUiSetting("erogamescapeOnRegistration", value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50">
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="flex gap-2">
        <Button type="button" disabled={!ready || starting || pending > 0 || update.status === "running"} onClick={startErogamescapeUpdate}>{t("erogamescape.update")}</Button>
      </div>
      {pending > 0 && <p role="status" className="text-sm text-muted-foreground">{t("erogamescape.pendingOperation")}</p>}
      {!startError && update.status !== "idle" && <p role={update.status === "failed" ? "alert" : "status"} className={update.status === "failed" ? "text-sm text-destructive" : "text-sm text-muted-foreground"}>{t(`erogamescape.updateStatus.${update.status}`)}</p>}
      {startError && <p role="alert" className="text-sm text-destructive">{t("erogamescape.startError")}</p>}
    </section>
  );
}
