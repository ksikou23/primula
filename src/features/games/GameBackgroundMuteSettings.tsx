import { forwardRef, useEffect, useId, useImperativeHandle, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export type GameBackgroundMuteOverride = {
  gameId: string;
  enabled: boolean | null;
  delaySeconds: number | null;
};

type Props = {
  settings: GameBackgroundMuteOverride | undefined;
  disabled: boolean;
  globalDelaySeconds: number | null;
  onEnabledChange: (enabled: boolean | null) => void;
  onDelayChange: (delaySeconds: number | null) => Promise<boolean>;
};

export type GameBackgroundMuteSettingsHandle = {
  saveDelay: () => Promise<boolean>;
};

export const GameBackgroundMuteSettings = forwardRef<GameBackgroundMuteSettingsHandle, Props>(
  function GameBackgroundMuteSettings({ settings, disabled, globalDelaySeconds, onEnabledChange, onDelayChange }, ref) {
    const { t } = useTranslation();
    const enabledId = useId();
    const delayId = useId();
    const [delayValue, setDelayValue] = useState("");
    const [delayError, setDelayError] = useState(false);
    const [saveError, setSaveError] = useState(false);
    const pendingSave = useRef<Promise<boolean> | null>(null);

    useEffect(() => {
      setDelayValue(settings?.delaySeconds?.toString() ?? "");
      setDelayError(false);
    }, [settings?.delaySeconds]);

    async function saveDelayValue(): Promise<boolean> {
      if (delayValue === "") {
        if (settings?.delaySeconds == null) {
          setDelayError(false);
          return true;
        }
        setDelayError(false);
        if (!(await onDelayChange(null))) {
          setDelayValue(settings.delaySeconds.toString());
          setSaveError(true);
          return false;
        }
        setSaveError(false);
        return true;
      }

      const delaySeconds = Number(delayValue);
      if (!Number.isInteger(delaySeconds) || delaySeconds < 0 || delaySeconds > 60) {
        setDelayError(true);
        return false;
      }
      if (delaySeconds === settings?.delaySeconds) {
        setDelayError(false);
        return true;
      }
      setDelayError(false);
      if (!(await onDelayChange(delaySeconds))) {
        setDelayValue(settings?.delaySeconds?.toString() ?? "");
        setSaveError(true);
        return false;
      }
      setSaveError(false);
      return true;
    }

    function saveDelay(): Promise<boolean> {
      if (pendingSave.current) return pendingSave.current;
      const operation = saveDelayValue();
      pendingSave.current = operation;
      void operation.finally(() => {
        pendingSave.current = null;
      });
      return operation;
    }

    useImperativeHandle(ref, () => ({ saveDelay }));

    return (
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-4">
          <label htmlFor={enabledId} className="text-sm">
            {t("games.backgroundMute.enabledLabel")}
          </label>
          <select
            id={enabledId}
            value={settings?.enabled == null ? "inherit" : settings.enabled ? "enabled" : "disabled"}
            disabled={disabled || settings === undefined}
            onChange={(event) => {
              const value = event.currentTarget.value;
              if (value === "inherit") onEnabledChange(null);
              else if (value === "enabled") onEnabledChange(true);
              else if (value === "disabled") onEnabledChange(false);
            }}
            className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
          >
            <option value="inherit">{t("games.backgroundMute.inherit")}</option>
            <option value="enabled">{t("games.backgroundMute.enabled")}</option>
            <option value="disabled">{t("games.backgroundMute.disabled")}</option>
          </select>
        </div>
        <div className="flex items-center justify-between gap-4">
          <label htmlFor={delayId} className="text-sm">
            {t("games.backgroundMute.delayLabel")}
          </label>
          <div className="flex shrink-0 items-center gap-2">
            <Tooltip>
              <TooltipTrigger
                render={
                  <Input
                    id={delayId}
                    type="number"
                    min={0}
                    max={60}
                    step={1}
                    value={delayValue}
                    placeholder={globalDelaySeconds?.toString() ?? ""}
                    disabled={disabled || settings === undefined}
                    aria-invalid={delayError}
                    onChange={(event) => {
                      setDelayValue(event.currentTarget.value);
                      setDelayError(false);
                      setSaveError(false);
                    }}
                    onBlur={() => void saveDelay()}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        event.currentTarget.blur();
                      }
                    }}
                    className="w-32"
                  />
                }
              />
              <TooltipContent>{t("games.backgroundMute.delayTooltip")}</TooltipContent>
            </Tooltip>
            <span className="text-sm text-muted-foreground">{t("games.backgroundMute.seconds")}</span>
          </div>
        </div>
        {delayError && (
          <p role="alert" className="text-sm text-destructive">
            {t("games.backgroundMute.invalidDelay")}
          </p>
        )}
        {saveError && (
          <p role="alert" className="text-sm text-destructive">
            {t("games.backgroundMuteSaveError")}
          </p>
        )}
      </div>
    );
  },
);
