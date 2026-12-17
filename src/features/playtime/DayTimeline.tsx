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
  showGames,
}: {
  activities: DailyActivity[];
  settings: PlaytimeSettings;
  /** Whether rows name their game; the page of a single game shows only the times. */
  showGames: boolean;
}) {
  const { t } = useTranslation();
  const gameTitle = useGameTitle();
  return (
    <div>
      <div
        aria-hidden="true"
        className={`relative h-5 text-xs text-muted-foreground tabular-nums ${showGames ? "ml-16" : ""}`}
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
          const blocks = activityBlocks(activity.activityMinutes);
          const times = (
            <>
              <div
                aria-hidden="true"
                className={`relative overflow-hidden rounded-sm bg-muted ${showGames ? "h-6" : "h-10"}`}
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
              {showGames ? (
                <div className="flex items-start gap-4">
                  <div className="w-12 shrink-0">
                    <GameThumbnail gameId={activity.gameId} revision="" />
                  </div>
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex items-baseline justify-between gap-4">
                      <span className="min-w-0 break-words font-medium">
                        {gameTitle(activity.gameId, activity.title) ?? t("games.unknownTitle")}
                      </span>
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
