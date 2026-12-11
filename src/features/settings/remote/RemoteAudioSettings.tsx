import { useEffect, useId, useRef, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Disclosure } from "./RemoteSections";

export type RemoteAudioSettingsValue = { isolate: boolean; deviceId: string | null };
export type OutputDevice = { id: string; name: string; isDefault: boolean; isCommunications: boolean };

/** Chooses a dedicated output for the streamed game, muted during the stream so the game stays silent on the PC. */
export function RemoteAudioSettings() {
  const { t } = useTranslation();
  const isolateId = useId();
  const deviceSelectId = useId();
  const [settings, setSettings] = useState<RemoteAudioSettingsValue | null>(null);
  const [devices, setDevices] = useState<OutputDevice[] | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [devicesError, setDevicesError] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [saving, setSaving] = useState(false);
  const mounted = useRef(false);

  async function loadSettings() {
    try {
      const current = await invoke<RemoteAudioSettingsValue>("get_remote_audio_settings");
      if (!mounted.current) return;
      setSettings(current);
      setLoadError(false);
    } catch (reason) {
      console.error("Failed to load remote audio settings:", reason);
      if (mounted.current) setLoadError(true);
    }
  }

  async function loadDevices() {
    try {
      const current = await invoke<OutputDevice[]>("list_output_devices");
      if (!mounted.current) return;
      setDevices(current);
      setDevicesError(false);
    } catch (reason) {
      console.error("Failed to list output devices:", reason);
      if (mounted.current) setDevicesError(true);
    }
  }

  useEffect(() => {
    mounted.current = true;
    void loadSettings();
    void loadDevices();
    return () => {
      mounted.current = false;
    };
  }, []);

  async function save(next: RemoteAudioSettingsValue) {
    setSaving(true);
    setSaveError(false);
    try {
      await invoke("set_remote_audio_settings", { settings: next });
      if (mounted.current) setSettings(next);
    } catch (reason) {
      console.error("Failed to save remote audio settings:", reason);
      if (mounted.current) setSaveError(true);
    } finally {
      if (mounted.current) setSaving(false);
    }
  }

  const selected = devices?.find((device) => device.id === settings?.deviceId);
  const missing = settings?.deviceId != null && devices !== null && !selected;
  const selectedIsDefault = selected?.isDefault ?? false;
  const selectedIsCommunications = !selectedIsDefault && (selected?.isCommunications ?? false);

  function deviceLabel(device: OutputDevice) {
    if (device.isDefault) return t("remoteAdmin.audioIsolation.defaultDevice", { name: device.name });
    if (device.isCommunications) return t("remoteAdmin.audioIsolation.communicationsDevice", { name: device.name });
    return device.name;
  }

  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={isolateId} className="text-base font-semibold">
            {t("remoteAdmin.audioIsolation.title")}
          </label>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.audioIsolation.description")}</p>
        </div>
        <Switch.Root
          id={isolateId}
          checked={settings?.isolate ?? false}
          disabled={saving || !settings || (!settings.isolate && (!settings.deviceId || selectedIsDefault))}
          onCheckedChange={(isolate) => {
            if (settings) void save({ ...settings, isolate });
          }}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="space-y-1">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <label htmlFor={deviceSelectId} className="text-sm">
            {t("remoteAdmin.audioIsolation.device")}
          </label>
          <div className="flex min-w-0 items-center gap-2">
            <select
              id={deviceSelectId}
              value={settings?.deviceId ?? ""}
              disabled={saving || !settings || devices === null}
              onChange={(event) => {
                const deviceId = event.currentTarget.value || null;
                if (settings) void save({ isolate: settings.isolate && deviceId !== null, deviceId });
              }}
              className="h-10 min-w-0 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
            >
              <option value="">{t("remoteAdmin.audioIsolation.noDevice")}</option>
              {devices?.map((device) => (
                <option key={device.id} value={device.id} disabled={device.isDefault}>
                  {deviceLabel(device)}
                </option>
              ))}
              {missing && <option value={settings.deviceId!}>{t("remoteAdmin.audioIsolation.missingDevice")}</option>}
            </select>
            <Button type="button" variant="outline" disabled={saving} onClick={() => void loadDevices()}>
              {t("remoteAdmin.audioIsolation.refresh")}
            </Button>
          </div>
        </div>
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.audioIsolation.deviceDescription")}</p>
        <Disclosure summary={t("remoteAdmin.audioIsolation.noFreeDevice")}>
          <p className="text-muted-foreground">{t("remoteAdmin.audioIsolation.virtualDeviceHint")}</p>
        </Disclosure>
      </div>
      {settings?.isolate && selectedIsDefault && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.defaultSelected")}
        </p>
      )}
      {selectedIsCommunications && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.communicationsSelected")}
        </p>
      )}
      {settings?.isolate && missing && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.deviceMissing")}
        </p>
      )}
      {loadError && (
        <div role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.loadError")}{" "}
          <Button type="button" variant="outline" onClick={() => void loadSettings()}>
            {t("remoteAdmin.retryPort")}
          </Button>
        </div>
      )}
      {devicesError && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.devicesError")}
        </p>
      )}
      {saveError && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.audioIsolation.saveError")}
        </p>
      )}
    </section>
  );
}
