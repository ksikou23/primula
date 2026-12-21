import { useEffect, useMemo, useState } from "react";
import { Menu } from "@base-ui/react/menu";
import { invoke } from "@tauri-apps/api/core";
import { Ellipsis, Monitor, Radio } from "lucide-react";
import { useTranslation } from "react-i18next";
import { BackButton } from "@/components/BackButton";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { useSettingsSnapshot } from "@/settings";
import { BrandLink, BrandName } from "../brands/BrandName";
import type { Brand } from "../brands/brands";
import { DayTimeline } from "../playtime/DayTimeline";
import { PlaytimeChart, type PlaytimeDay } from "../playtime/PlaytimeHistory";
import { PlaytimeHistoryDateSelector } from "../playtime/PlaytimeHistoryDateSelector";
import { availableHistoryDates, localToday } from "../playtime/activity";
import { formatPlaytime, formatTypicalPlaytime } from "../playtime/playtime";
import { GameDetailTitle } from "./GameDetailFeature";
import { GamePageLink } from "./GamePageLink";
import { createShortcut, ShortcutResultDialog, type ShortcutResult } from "./GameShortcut";
import { showsRomanized, titleForLanguage } from "./gameLanguage";
import { erogamescapeGameUrl, vndbGameUrl } from "./linkResults";
import { PeerGameBadges, PeerGameThumbnail } from "./PeerGameThumbnail";
import { usePeerGames, type PeerGame } from "./peerGames";
import { usePeerGameStream } from "./usePeerGameStream";

/** What the game's PC tells about it besides what the list has. */
type PeerGameDetails = {
  linkedId: number | null;
  vndbId: string | null;
  brand: Brand | null;
  romanizedBrand: Brand | null;
  totalPlaytimeSeconds: number;
  typicalPlaytimeMinutes: number | null;
  days: PlaytimeDay[];
  /** The day `activity` is of. */
  date: string;
  activity: { playtimeSeconds: number; activityMinutes: number[] } | null;
};

function errorKey(error: unknown) {
  switch (error) {
    case "not_found":
      return "history.gameNotFound";
    // A PC from before game details does not know the request.
    case "peer_invalid_response":
    case "peer_protocol_mismatch":
      return "games.peer.detailsOutdated";
    case "peer_unreachable":
    case "peer_unavailable":
    case "peer_timed_out":
      return "games.peer.detailsUnreachable";
    default:
      return "history.gameLoadError";
  }
}

/** The details of a game on another PC. They are only shown: changing them is left to that PC. */
export function PeerGameDetailFeature({
  initialGame,
  backLabel,
  onBack,
}: {
  initialGame: PeerGame;
  backLabel: string;
  onBack: () => void;
}) {
  const { t, i18n } = useTranslation();
  const language = i18n.resolvedLanguage ?? i18n.language;
  const { playtime: settings } = useSettingsSnapshot();
  const peerGames = usePeerGames();
  // The game as it was opened stays shown while its PC does not answer.
  const game = peerGames.games.find((item) => item.gameId === initialGame.gameId) ?? initialGame;
  const { gameId, pcId, peerGameId } = game;
  const stream = usePeerGameStream(gameId);
  const [details, setDetails] = useState<PeerGameDetails | null>(null);
  const [error, setError] = useState<unknown>(null);
  // The day chosen, or none for the last one with playtime.
  const [date, setDate] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const [shortcut, setShortcut] = useState<ShortcutResult | null>(null);

  // Read again when the list tells that the game was played meanwhile.
  useEffect(() => {
    let cancelled = false;
    setError(null);
    invoke<PeerGameDetails>("get_peer_game_details", { pcId, gameId: peerGameId, date })
      .then((result) => {
        if (!cancelled) setDetails(result);
      })
      .catch((reason: unknown) => {
        if (cancelled) return;
        console.error("Failed to load the details of a game on another PC:", reason);
        setError(reason);
      });
    return () => {
      cancelled = true;
    };
  }, [pcId, peerGameId, date, retry, game.totalPlaytimeSeconds, game.lastPlayedAt]);

  const title = titleForLanguage(game.title, game.romanizedTitle, language) ?? t("games.unknownTitle");
  const romanized = showsRomanized(language);
  const shownBrand = (romanized && details?.romanizedBrand) || details?.brand;
  const brand =
    shownBrand && romanized && shownBrand.romanizedName
      ? { ...shownBrand, name: shownBrand.romanizedName }
      : shownBrand;
  const totalSeconds = details?.totalPlaytimeSeconds ?? game.totalPlaytimeSeconds;
  const typicalMinutes = details?.typicalPlaytimeMinutes;
  const today = localToday();
  const days = details?.days;
  const dates = useMemo(
    () =>
      availableHistoryDates(
        (days ?? []).map((day) => day.date),
        today,
      ),
    [days, today],
  );
  const selectedDate = date ?? details?.date ?? today;
  const dayLoaded = details?.date === selectedDate;
  const showLoading = useDelayedNotice(!dayLoaded && error === null, undefined, 1000);

  return (
    <section className="mx-auto w-full max-w-3xl space-y-4">
      <div className="flex min-h-8 items-start gap-4">
        <BackButton label={backLabel} onBack={onBack} />
        <p className="flex min-h-8 min-w-0 items-center gap-2 text-sm">
          <Monitor aria-hidden="true" className="size-4 shrink-0" />
          <span className="min-w-0 break-words">{game.pcName}</span>
        </p>
        <Menu.Root>
          <Menu.Trigger
            render={
              <Button
                type="button"
                variant="outline"
                size="icon"
                className="ml-auto"
                aria-label={t("games.peer.menu")}
              />
            }
          >
            <Ellipsis aria-hidden="true" />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Positioner align="end" sideOffset={4} className="z-50">
              <Menu.Popup className="min-w-52 rounded-lg border border-border bg-popover p-1 text-sm text-popover-foreground shadow-md outline-none">
                <Menu.Item
                  className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                  onClick={() =>
                    void createShortcut("create_peer_game_shortcut", {
                      pcId,
                      gameId: peerGameId,
                      title: titleForLanguage(game.title, game.romanizedTitle, language),
                      pcName: game.pcName,
                    }).then(setShortcut)
                  }
                >
                  {t("games.shortcut.create")}
                </Menu.Item>
              </Menu.Popup>
            </Menu.Positioner>
          </Menu.Portal>
        </Menu.Root>
        <ShortcutResultDialog result={shortcut} onClose={() => setShortcut(null)} />
      </div>
      <div className="flex items-start gap-6">
        <div className="relative w-32 shrink-0">
          <PeerGameThumbnail game={game} />
          <PeerGameBadges game={game} />
        </div>
        <div className="min-w-0 flex-1 space-y-3">
          <GameDetailTitle title={title} />
          <div className="flex flex-wrap items-start gap-x-8 gap-y-3">
            <div className="min-w-0 flex-1 basis-72 space-y-3">
              <div className="space-y-1 text-sm">
                {details && (
                  <>
                    <div className="flex flex-wrap items-center gap-2">
                      <span>{t("brands.gameBrand")}:</span>
                      {brand ? <BrandName brand={brand} /> : <span>{t("brands.unassigned")}</span>}
                    </div>
                    <div className="flex flex-wrap items-start gap-x-4 gap-y-1">
                      {details.linkedId === null && !details.vndbId && (
                        <p className="text-muted-foreground">{t("erogamescape.notLinked")}</p>
                      )}
                      {details.linkedId !== null && (
                        <>
                          <span className="text-muted-foreground">ErogameScape:</span>
                          <GamePageLink
                            site="ErogameScape"
                            id={details.linkedId}
                            title={title}
                            url={erogamescapeGameUrl(details.linkedId)}
                          />
                        </>
                      )}
                      {brand && <BrandLink brand={brand} label={t("brands.gameBrand")} />}
                    </div>
                    {details.vndbId && (
                      <div className="flex flex-wrap items-start gap-x-4 gap-y-1">
                        <span className="text-muted-foreground">VNDB:</span>
                        <GamePageLink site="VNDB" id={details.vndbId} title={title} url={vndbGameUrl(details.vndbId)} />
                      </div>
                    )}
                  </>
                )}
              </div>
              <div className="space-y-1">
                <Button type="button" disabled={stream.busy} onClick={() => void stream.open()}>
                  <Radio aria-hidden="true" />
                  {t("games.peer.playLabel")}
                </Button>
                {game.running === null && !game.streaming && (
                  <p role="status" className="text-sm text-muted-foreground">
                    {t("games.peer.unknown")}
                  </p>
                )}
                {stream.error && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("games.peer.openError")}
                  </p>
                )}
              </div>
            </div>
            <div className="w-56 space-y-1 tabular-nums">
              <p className="text-lg font-semibold">
                {t("playtime.total", { time: formatPlaytime(totalSeconds, settings, t) })}
              </p>
              {typicalMinutes && (
                <>
                  <p className="text-sm text-muted-foreground">
                    {formatTypicalPlaytime(typicalMinutes, totalSeconds, t)}
                  </p>
                  <div aria-hidden="true" className="h-2 overflow-hidden rounded-full bg-muted">
                    <div
                      className="h-full bg-primary"
                      style={{ width: `${Math.min(100, (totalSeconds / (typicalMinutes * 60)) * 100)}%` }}
                    />
                  </div>
                </>
              )}
            </div>
          </div>
        </div>
      </div>
      {error !== null && (
        <div role="alert" className="flex items-center justify-between gap-4 text-sm text-destructive">
          <span>{t(errorKey(error), { pc: game.pcName })}</span>
          <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>
            {t("audio.retry")}
          </Button>
        </div>
      )}
      {details && (
        <>
          <PlaytimeChart
            days={details.days}
            dates={dates}
            today={today}
            selectedDate={selectedDate}
            settings={settings}
            locale={language}
            onSelect={setDate}
          />
          <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
            <div className="flex items-center gap-2">
              <PlaytimeHistoryDateSelector
                selectedDate={selectedDate}
                dates={dates}
                today={today}
                onSelectDate={setDate}
              />
            </div>
            {dayLoaded && details.activity && (
              <p className="text-lg font-semibold tabular-nums">
                {t("history.dailyTotal", { time: formatPlaytime(details.activity.playtimeSeconds, settings, t) })}
              </p>
            )}
          </div>
          {dayLoaded && details.activity && (
            <DayTimeline activities={[{ gameId, title, ...details.activity }]} settings={settings} />
          )}
          {dayLoaded && !details.activity && <p className="text-sm text-muted-foreground">{t("history.empty")}</p>}
        </>
      )}
      {showLoading && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("history.loading")}
        </p>
      )}
    </section>
  );
}
