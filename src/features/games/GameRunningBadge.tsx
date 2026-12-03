import { useTranslation } from "react-i18next";

export function GameRunningBadge() {
  const { t } = useTranslation();

  return (
    <span className="pointer-events-none absolute top-2 left-2 flex items-center gap-1 rounded-md bg-black/80 px-2 py-1 text-xs font-medium text-white">
      <span aria-hidden="true" className="text-green-400">
        ●
      </span>
      {t("games.running")}
    </span>
  );
}
