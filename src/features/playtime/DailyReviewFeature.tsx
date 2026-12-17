import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PlaytimeHistory } from "./PlaytimeHistory";
import { usePlaytimeSaved } from "./usePlaytimeSaved";
import { useGameData, initialPlaytimeHistory } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";

export function DailyReviewFeature({
  reviewDate,
  onReviewDateChange,
  onOpenGame,
}: {
  /** The day to show first instead of the latest one with records. */
  reviewDate: string | null;
  onReviewDateChange: (date: string) => void;
  onOpenGame: (gameId: string) => void;
}) {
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
        initialHistory={history}
        initialSettings={playtime}
        initialSavedRevision={data?.playtimeRevision}
        initialDate={reviewDate ?? undefined}
        onOpenGame={(gameId, date) => {
          // Coming back from the game shows the same day again.
          onReviewDateChange(date);
          onOpenGame(gameId);
        }}
      />
    </section>
  );
}
