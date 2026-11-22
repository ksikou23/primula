import { useState, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setUiSetting, useSettingsSnapshot } from "@/settings";

type UpdateStatus = "idle" | "running" | "success" | "cancelled" | "failed";
let status: UpdateStatus = "idle";
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
function setStatus(value: UpdateStatus) {
  status = value;
  for (const listener of listeners) listener();
}

async function update() {
  if (status === "running") return;
  setStatus("running");
  try {
    await invoke("update_erogamescape");
    setStatus("success");
  } catch (error) {
    if (error === "cancelled") setStatus("cancelled");
    else {
      console.error("ErogameScape update failed:", error);
      setStatus("failed");
    }
  }
}

export function ErogamescapeSettings() {
  const { t } = useTranslation();
  const updateStatus = useSyncExternalStore(subscribe, () => status);
  const { values, saving } = useSettingsSnapshot();
  const [cancelError, setCancelError] = useState(false);

  async function cancel() {
    try {
      await invoke("cancel_erogamescape_update");
      setCancelError(false);
    } catch (error) {
      console.error("Could not cancel ErogameScape update:", error);
      setCancelError(true);
    }
  }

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
        <Button type="button" disabled={updateStatus === "running"} onClick={() => { setCancelError(false); void update(); }}>{t("erogamescape.update")}</Button>
        {updateStatus === "running" && <Button type="button" variant="outline" onClick={() => void cancel()}>{t("common.cancel")}</Button>}
      </div>
      {updateStatus !== "idle" && <p role={updateStatus === "failed" ? "alert" : "status"} className={updateStatus === "failed" ? "text-sm text-destructive" : "text-sm text-muted-foreground"}>{t(`erogamescape.updateStatus.${updateStatus}`)}</p>}
      {cancelError && updateStatus === "running" && <p role="alert" className="text-sm text-destructive">{t("erogamescape.cancelError")}</p>}
    </section>
  );
}
