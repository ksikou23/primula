import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PlaytimeHistory } from "./PlaytimeHistory";
import { usePlaytimeSaved } from "./usePlaytimeSaved";
import { useGameData, initialPlaytimeHistory } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";

export function DailyReviewFeature() {
  const { t } = useTranslation();
  const saved = usePlaytimeSaved();
  const { data } = useGameData();
  const { playtime } = useSettingsSnapshot();
  const history = useMemo(() => (data ? initialPlaytimeHistory(data) : undefined), [data]);
  const showSavedError = useDelayedNotice(saved.error);
  return (
    <section className="mx-auto w-full max-w-6xl space-y-6">
      <h1 className="break-words text-2xl font-semibold tracking-tight">{t("history.title")}</h1>
      {showSavedError && (
        <p role="alert" className="text-sm text-destructive">
          {t("history.autoUpdateError")}
        </p>
      )}
      <PlaytimeHistory
        saved={saved}
        preserveCenterOnResize
        initialHistory={history}
        initialSettings={playtime}
        initialSavedRevision={data?.playtimeRevision}
      />
    </section>
  );
}
