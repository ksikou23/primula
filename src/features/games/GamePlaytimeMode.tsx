import { useTranslation } from "react-i18next";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { PlaytimeMode, PlaytimeSettings } from "../playtime/playtime";

type Props = {
  gameId: string;
  mode: PlaytimeMode | undefined;
  settings: PlaytimeSettings;
  saving: boolean;
  onChange: (value: string) => void;
};

export function GamePlaytimeMode({ gameId, mode, settings, saving, onChange }: Props) {
  const { t } = useTranslation();

  return (
    <div className="space-y-1">
      <label htmlFor={`playtime-mode-${gameId}`} className="block text-sm text-muted-foreground">
        {t("playtime.gameMode")}
      </label>
      <Tooltip>
        <TooltipTrigger
          disabled={settings.individualEnabled}
          render={
            <div
              role="group"
              aria-label={t("playtime.gameMode")}
              tabIndex={settings.individualEnabled ? undefined : 0}
              className="w-fit max-w-full rounded-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            />
          }
        >
          <select
            id={`playtime-mode-${gameId}`}
            value={mode ?? ""}
            disabled={!settings.individualEnabled || saving || mode === undefined}
            onChange={(event) => onChange(event.currentTarget.value)}
            className={`h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50 ${!settings.individualEnabled ? "pointer-events-none" : ""}`}
          >
            <option value="" disabled>{t("playtime.loading")}</option>
            <option value="inherit">{t("playtime.modeInherit")}</option>
            <option value="running">{t("playtime.modeRunning")}</option>
            <option value="active">{t("playtime.modeActive")}</option>
          </select>
        </TooltipTrigger>
        <TooltipContent>
          <div className="space-y-1">
            <p>{t("playtime.individualDisabled")}</p>
            <p>{t("playtime.followingGlobalMode", {
              mode: t(settings.activeOnly ? "playtime.modeActive" : "playtime.modeRunning"),
            })}</p>
          </div>
        </TooltipContent>
      </Tooltip>
    </div>
  );
}
