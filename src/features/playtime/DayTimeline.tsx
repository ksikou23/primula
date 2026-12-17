import { useTranslation } from "react-i18next";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useGameTitle } from "../games/useGameTitle";
import { GameThumbnail } from "../games/GameThumbnail";
import { activityBlocks, formatMinute } from "./activity";
import type { DailyActivity } from "./PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "./playtime";

const TICK_HOURS = [0, 3, 6, 9, 12, 15, 18, 21, 24];
const position = (minute: number) => `${(minute / 1440) * 100}%`;

/** When games were played on a day, each in its own row on the same axis from 0 to 24 o'clock. */
export function DayTimeline({
  activities,
  settings,
  onOpenGame,
}: {
  activities: DailyActivity[];
  settings: PlaytimeSettings;
  /** Opens a game from its row; without it only the times are shown, for the page of a single game. */
  onOpenGame?: (gameId: string) => void;
}) {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  return (
    <div>
      <div
        aria-hidden="true"
        className={`relative h-5 text-xs text-muted-foreground tabular-nums ${onOpenGame ? "ml-16" : ""}`}
      >
        {TICK_HOURS.map((hour) => (
          <span
            key={hour}
            className={`absolute ${hour === 0 ? "" : hour === 24 ? "-translate-x-full" : "-translate-x-1/2"}`}
            style={{ left: position(hour * 60) }}
          >
            {formatMinute(hour * 60)}
          </span>
        ))}
      </div>
      <ul className="space-y-5">
        {activities.map((activity) => {
          const title = gameTitle(activity.gameId, activity.title) ?? t("games.unknownTitle");
          const blocks = activityBlocks(activity.activityMinutes);
          const times = (
            <>
              <div
                aria-hidden="true"
                className={`relative overflow-hidden rounded-sm bg-muted ${onOpenGame ? "h-6" : "h-10"}`}
              >
                {TICK_HOURS.slice(1, -1).map((hour) => (
                  <div
                    key={hour}
                    className="absolute inset-y-0 w-px bg-foreground/10"
                    style={{ left: position(hour * 60) }}
                  />
                ))}
                {blocks.map((block) => (
                  <Tooltip key={block.start}>
                    <TooltipTrigger
                      render={
                        <div
                          className="absolute inset-y-0 min-w-1 rounded-xs bg-primary"
                          style={{ left: position(block.start), width: position(block.end - block.start) }}
                        />
                      }
                    />
                    <TooltipContent className="tabular-nums">
                      {formatMinute(block.start)}–{formatMinute(block.end)}
                    </TooltipContent>
                  </Tooltip>
                ))}
              </div>
              <p className="flex flex-wrap gap-x-4 text-sm text-muted-foreground tabular-nums">
                {blocks.map((block) => (
                  <span key={block.start}>
                    {formatMinute(block.start)}–{formatMinute(block.end)}
                  </span>
                ))}
              </p>
            </>
          );
          return (
            <li key={activity.gameId}>
              {onOpenGame ? (
                <div className="flex items-start gap-4">
                  <button
                    type="button"
                    className="w-12 shrink-0 rounded-md focus-visible:outline-2 focus-visible:outline-ring"
                    aria-label={t("games.openDetails", { title })}
                    onClick={() => onOpenGame(activity.gameId)}
                  >
                    <GameThumbnail gameId={activity.gameId} revision="" />
                  </button>
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex items-baseline justify-between gap-4">
                      <button
                        type="button"
                        className="min-w-0 break-words rounded-sm text-left font-medium underline-offset-4 hover:underline focus-visible:outline-2 focus-visible:outline-ring"
                        onClick={() => onOpenGame(activity.gameId)}
                      >
                        {title}
                      </button>
                      <span className="shrink-0 font-medium tabular-nums">
                        {formatPlaytime(activity.playtimeSeconds, settings, t)}
                      </span>
                    </div>
                    {times}
                  </div>
                </div>
              ) : (
                <div className="space-y-1">{times}</div>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
