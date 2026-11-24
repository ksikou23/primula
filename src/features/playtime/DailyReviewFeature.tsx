import { useTranslation } from "react-i18next";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PlaytimeHistory } from "./PlaytimeHistory";
import { usePlaytimeSaved } from "./usePlaytimeSaved";

export function DailyReviewFeature() {
  const { t } = useTranslation();
  const saved = usePlaytimeSaved();
  const showSavedError = useDelayedNotice(saved.error);
  return (
    <section className="mx-auto w-full max-w-6xl space-y-6">
      <h1 className="break-words text-2xl font-semibold tracking-tight">{t("history.title")}</h1>
      {showSavedError && <p role="alert" className="text-sm text-destructive">{t("history.autoUpdateError")}</p>}
      <PlaytimeHistory saved={saved} preserveCenterOnResize />
    </section>
  );
}
