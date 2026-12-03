import { useTranslation } from "react-i18next";
import type { PlaytimeMode } from "../playtime/playtime";

type Props = {
  gameId: string;
  mode: PlaytimeMode | undefined;
  saving: boolean;
  onChange: (value: string) => void;
};

export function GamePlaytimeMode({ gameId, mode, saving, onChange }: Props) {
  const { t } = useTranslation();

  return (
    <div className="space-y-1">
      <label htmlFor={`playtime-mode-${gameId}`} className="block text-sm text-muted-foreground">
        {t("playtime.gameMode")}
      </label>
      <select
        id={`playtime-mode-${gameId}`}
        value={mode ?? ""}
        disabled={saving || mode === undefined}
        onChange={(event) => onChange(event.currentTarget.value)}
        className="h-10 max-w-full rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
      >
        <option value="" disabled>
          {t("playtime.loading")}
        </option>
        <option value="inherit">{t("playtime.modeInherit")}</option>
        <option value="running">{t("playtime.modeRunning")}</option>
        <option value="active">{t("playtime.modeActive")}</option>
      </select>
    </div>
  );
}
