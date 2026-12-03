import { useEffect, useMemo, useRef, useState } from "react";
import { CalendarIcon, ChevronLeft, ChevronRight } from "lucide-react";
import { differenceInCalendarDays, format } from "date-fns";
import { enUS, ja } from "date-fns/locale";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { adjacentHistoryDates, localDateString, parseLocalDate } from "./activity";

export function PlaytimeHistoryDateSelector({
  selectedDate,
  dates,
  today,
  onSelectDate,
}: {
  selectedDate: string;
  dates: string[];
  today: string;
  onSelectDate: (date: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [calendarOpen, setCalendarOpen] = useState(false);
  const [calendarMonth, setCalendarMonth] = useState<{ selectedDate: string; month: Date } | null>(null);
  const calendarRef = useRef<HTMLDivElement>(null);
  const keyboardFocus = useRef<string | null>(null);
  const availableDates = useMemo(() => new Set(dates), [dates]);
  const { previous, next } = adjacentHistoryDates(dates, selectedDate);

  useEffect(() => {
    const target = keyboardFocus.current;
    if (!target) return;
    keyboardFocus.current = null;
    const button = calendarRef.current?.querySelector<HTMLButtonElement>(`td[data-day="${target}"] button`);
    if (button) {
      button.focus();
    } else {
      console.error("Failed to focus calendar date:", target);
    }
  }, [calendarMonth]);

  function changeCalendarOpen(open: boolean) {
    setCalendarOpen(open);
    if (!open) {
      setCalendarMonth(null);
      keyboardFocus.current = null;
    }
  }

  return (
    <>
      <Button
        type="button"
        variant="outline"
        size="sm"
        aria-label={t("history.previousDay")}
        disabled={!previous}
        onClick={() => previous && onSelectDate(previous)}
      >
        <ChevronLeft aria-hidden="true" />
      </Button>
      <Popover open={calendarOpen} onOpenChange={changeCalendarOpen}>
        <PopoverTrigger
          render={
            <Button
              type="button"
              variant="outline"
              size="sm"
              aria-label={t("history.date", { date: selectedDate })}
              disabled={dates.length === 0}
            />
          }
        >
          <CalendarIcon aria-hidden="true" />
          {selectedDate}
        </PopoverTrigger>
        <PopoverContent
          className="w-auto p-0"
          align="start"
          ref={calendarRef}
          onKeyDownCapture={(event) => {
            if (
              (event.key !== "ArrowLeft" && event.key !== "ArrowRight") ||
              event.shiftKey ||
              event.ctrlKey ||
              event.altKey ||
              event.metaKey ||
              !(event.target instanceof HTMLElement)
            )
              return;
            const day = event.target.closest("td[data-day]")?.getAttribute("data-day");
            if (!day) return;
            const adjacent = adjacentHistoryDates(dates, day);
            const target = event.key === "ArrowLeft" ? adjacent.previous : adjacent.next;
            // DayPicker searches at most 366 days through disabled dates.
            if (target && Math.abs(differenceInCalendarDays(parseLocalDate(target), parseLocalDate(day))) > 366) {
              event.preventDefault();
              event.stopPropagation();
              keyboardFocus.current = target;
              setCalendarMonth({ selectedDate, month: parseLocalDate(target) });
            }
          }}
        >
          <Calendar
            key={selectedDate}
            mode="single"
            required
            captionLayout="dropdown"
            selected={parseLocalDate(selectedDate)}
            month={calendarMonth?.selectedDate === selectedDate ? calendarMonth.month : parseLocalDate(selectedDate)}
            onMonthChange={(month) => setCalendarMonth({ selectedDate, month })}
            startMonth={parseLocalDate(dates[0] ?? today)}
            endMonth={parseLocalDate(today)}
            locale={i18n.resolvedLanguage === "ja" ? ja : enUS}
            labels={
              i18n.resolvedLanguage === "ja"
                ? {
                    labelNav: () => t("history.calendarNavigation"),
                    labelPrevious: () => t("history.previousMonth"),
                    labelNext: () => t("history.nextMonth"),
                    labelMonthDropdown: () => t("history.calendarMonth"),
                    labelYearDropdown: () => t("history.calendarYear"),
                    labelDayButton: (value, modifiers) =>
                      [
                        modifiers.today && t("history.calendarToday"),
                        format(value, "PPPP", { locale: ja }),
                        modifiers.selected && t("history.calendarSelected"),
                      ]
                        .filter(Boolean)
                        .join("、"),
                  }
                : undefined
            }
            disabled={(value) => !availableDates.has(localDateString(value))}
            onSelect={(value) => {
              onSelectDate(localDateString(value));
              changeCalendarOpen(false);
            }}
            autoFocus
          />
        </PopoverContent>
      </Popover>
      <Button
        type="button"
        variant="outline"
        size="sm"
        aria-label={t("history.nextDay")}
        disabled={!next}
        onClick={() => next && onSelectDate(next)}
      >
        <ChevronRight aria-hidden="true" />
      </Button>
    </>
  );
}
