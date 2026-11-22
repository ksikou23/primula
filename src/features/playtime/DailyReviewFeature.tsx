import { useTranslation } from "react-i18next";
import { PlaytimeHistory } from "./PlaytimeHistory";

export function DailyReviewFeature() {
  const { t } = useTranslation();
  return (
    <section className="mx-auto w-full max-w-3xl space-y-6">
      <h1 className="break-words text-2xl font-semibold tracking-tight">{t("history.title")}</h1>
      <PlaytimeHistory />
    </section>
  );
}
