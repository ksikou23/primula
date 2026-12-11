import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import type { Device } from "./useRemoteAccess";

/** The times the remote accepts for locking a device that returns from the background. */
const BACKGROUND_LOCK_CHOICES = [0, 60, 120, 300, 600];

/** Whether a device confirms with a passkey, and how soon it locks in the background. */
export function DeviceLockSettings({
  device,
  disabled,
  onUnlockChange,
  onBackgroundLockChange,
}: {
  device: Device;
  disabled: boolean;
  onUnlockChange: (method: Device["unlock"]) => void;
  onBackgroundLockChange: (seconds: number) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <label className="flex items-center gap-2 text-xs">
        <Switch.Root
          checked={device.unlock === "passkey"}
          disabled={disabled}
          onCheckedChange={(enabled) => onUnlockChange(enabled ? "passkey" : "none")}
          className="inline-flex h-4 w-7 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-3 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-3" />
        </Switch.Root>
        {t("remoteAdmin.requirePasskey")}
      </label>
      {device.unlock === "passkey" && (
        <label className="flex items-center gap-2 text-xs">
          {t("remoteAdmin.backgroundLock")}
          <select
            value={device.background_lock_seconds}
            disabled={disabled}
            onChange={(event) => onBackgroundLockChange(Number(event.target.value))}
            className="h-7 rounded-md border border-input bg-background px-2 text-xs"
          >
            {BACKGROUND_LOCK_CHOICES.map((seconds) => (
              <option key={seconds} value={seconds}>
                {seconds === 0
                  ? t("remoteAdmin.backgroundLockNow")
                  : t("remoteAdmin.backgroundLockMinutes", { count: seconds / 60 })}
              </option>
            ))}
          </select>
        </label>
      )}
    </>
  );
}
