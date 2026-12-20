import { useTranslation } from "react-i18next";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { formatPlaytime, type PlaytimeSettings } from "./playtime";

export type PlaytimeBar = {
  date: string;
  seconds: number;
  /** The full date, read out and shown while pointing at the bar. */
  name: string;
  /** The text below the bar. */
  label: string | null;
  selectable: boolean;
};

/** The playtime of consecutive days. Pressing a bar selects its day. */
export function PlaytimeBars({
  label,
  bars,
  selectedDate,
  settings,
  onSelect,
}: {
  label: string;
  bars: PlaytimeBar[];
  selectedDate?: string;
  settings: PlaytimeSettings;
  onSelect: (date: string) => void;
}) {
  const { t } = useTranslation();
  const longest = Math.max(...bars.map((bar) => bar.seconds));
  return (
    <div role="group" aria-label={label}>
      <div aria-hidden="true" className="h-5 border-b border-dashed text-xs text-muted-foreground tabular-nums">
        {longest > 0 && formatPlaytime(longest, settings, t)}
      </div>
      <div className="flex h-28 gap-0.5 border-b sm:gap-1">
        {bars.map((bar) => {
          const time = formatPlaytime(bar.seconds, settings, t);
          return (
            <Tooltip key={bar.date}>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    disabled={!bar.selectable}
                    aria-pressed={selectedDate === undefined ? undefined : bar.date === selectedDate}
                    aria-label={`${bar.name} ${time}`}
                    className="flex h-full min-w-0 flex-1 items-end justify-center rounded-t-sm not-disabled:hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
                    onClick={() => onSelect(bar.date)}
                  >
                    <span
                      className={`w-full max-w-10 rounded-t-sm bg-primary ${selectedDate === undefined || bar.date === selectedDate ? "" : "opacity-45"}`}
                      style={{
                        height: longest > 0 ? `${(bar.seconds / longest) * 100}%` : 0,
                        minHeight: bar.seconds > 0 ? 2 : 0,
                      }}
                    />
                  </button>
                }
              />
              <TooltipContent>
                {bar.name} <span className="tabular-nums">{time}</span>
              </TooltipContent>
            </Tooltip>
          );
        })}
      </div>
      <div
        aria-hidden="true"
        className={`mt-1 flex h-4 gap-0.5 text-xs text-muted-foreground tabular-nums sm:gap-1 ${bars.length > 12 ? "*:last:justify-end" : ""}`}
      >
        {bars.map((bar) => (
          <span key={bar.date} className="flex min-w-0 flex-1 justify-center whitespace-nowrap">
            {bar.label}
          </span>
        ))}
      </div>
    </div>
  );
}
