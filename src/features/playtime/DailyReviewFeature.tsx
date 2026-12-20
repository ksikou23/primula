import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Tabs, TabsIndicator, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PeriodReview } from "./PeriodReview";
import { PlaytimeHistory } from "./PlaytimeHistory";
import { localToday } from "./activity";
import { periodUnits, type ReviewPeriod } from "./period";
import { usePlaytimeSaved } from "./usePlaytimeSaved";
import { useGameData, initialPlaytimeHistory } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";

export function DailyReviewFeature({
  reviewPeriod,
  onReviewPeriodChange,
  onOpenGame,
}: {
  /** What to show instead of the latest day with records. */
  reviewPeriod: ReviewPeriod | null;
  onReviewPeriodChange: (period: ReviewPeriod | null) => void;
  onOpenGame: (gameId: string) => void;
}) {
  const { t } = useTranslation();
  const saved = usePlaytimeSaved();
  const { data } = useGameData();
  const { playtime } = useSettingsSnapshot();
  const history = useMemo(() => (data ? initialPlaytimeHistory(data) : undefined), [data]);
  const showSavedError = useDelayedNotice(saved.error);
  const unit = reviewPeriod?.unit ?? "day";
  return (
    <section className="mx-auto w-full max-w-6xl space-y-6">
      <h1 className="break-words text-2xl font-semibold tracking-tight">{t("history.title")}</h1>
      {showSavedError && (
        <p role="alert" className="text-sm text-destructive">
          {t("history.autoUpdateError")}
        </p>
      )}
      <Tabs
        value={unit}
        onValueChange={(value: ReviewPeriod["unit"]) =>
          onReviewPeriodChange(value === "day" ? null : { unit: value, date: reviewPeriod?.date ?? localToday() })
        }
      >
        <TabsList variant="line" className="relative w-fit" aria-label={t("history.unit.label")}>
          {(["day", ...periodUnits] as const).map((value) => (
            <TabsTrigger key={value} value={value} className="flex-none px-3">
              {t(`history.unit.${value}`)}
            </TabsTrigger>
          ))}
          <TabsIndicator />
        </TabsList>
      </Tabs>
      {reviewPeriod && reviewPeriod.unit !== "day" ? (
        playtime && (
          <PeriodReview
            unit={reviewPeriod.unit}
            date={reviewPeriod.date}
            savedRevision={saved.revision}
            settings={playtime}
            onChange={onReviewPeriodChange}
            onOpenGame={onOpenGame}
          />
        )
      ) : (
        <PlaytimeHistory
          saved={saved}
          initialHistory={history}
          initialSettings={playtime}
          initialSavedRevision={data?.playtimeRevision}
          initialDate={reviewPeriod?.date}
          onOpenGame={(gameId, date) => {
            // Coming back from the game shows the same day again.
            onReviewPeriodChange({ unit: "day", date });
            onOpenGame(gameId);
          }}
        />
      )}
    </section>
  );
}
