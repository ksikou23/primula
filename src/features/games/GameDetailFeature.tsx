import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { History, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { BackButton } from "@/components/BackButton";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { useGameData, initialPlaytimeHistory, reloadGameData } from "@/gameData";
import { useSettingsSnapshot } from "@/settings";
import { PlaytimeHistory } from "../playtime/PlaytimeHistory";
import { ScreenshotGallery } from "../screenshots/ScreenshotGallery";
import { formatPlaytime, formatTypicalPlaytime } from "../playtime/playtime";
import { usePlaytimeSaved } from "../playtime/usePlaytimeSaved";
import type { InitialGameBrand } from "../brands/brands";
import { GameSettings } from "./GameSettings";
import { ArchivedGameRetrieval } from "./ArchivedGameRetrieval";
import { GameMetadata } from "./GameMetadata";
import { GameRunningBadge } from "./GameRunningBadge";
import { GameThumbnail } from "./GameThumbnail";
import { useRunningGames } from "./runningGames";
import { useGameLaunch } from "./useGameLaunch";

export type GameDetails = { title: string | null; executablePath: string; linkedId: number | null };
export type InitialGameDetails = GameDetails & { initialBrand?: InitialGameBrand; initialRunning?: boolean };
type GameState = { status: "loading" } | { status: "error"; error: unknown } | ({ status: "loaded" } & GameDetails);

export function GameDetailTitle({ title }: { title: string }) {
  const titleRef = useRef<HTMLHeadingElement>(null);
  const [open, setOpen] = useState(false);
  const [truncated, setTruncated] = useState(false);

  useLayoutEffect(() => {
    const heading = titleRef.current;
    if (!heading) return;
    function measure() {
      if (!heading) return;
      const isTruncated = heading.scrollHeight > heading.clientHeight;
      setTruncated(isTruncated);
      if (!isTruncated) setOpen(false);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(heading);
    measure();
    return () => observer.disconnect();
  }, [title]);

  return (
    <Tooltip
      open={open}
      onOpenChange={(value) => {
        const heading = titleRef.current;
        setOpen(value && heading !== null && heading.scrollHeight > heading.clientHeight);
      }}
    >
      <TooltipTrigger
        render={
          <h1
            ref={titleRef}
            tabIndex={truncated ? 0 : undefined}
            className="line-clamp-2 break-words text-2xl font-semibold tracking-tight focus-visible:outline-2 focus-visible:outline-ring"
          >
            {title}
          </h1>
        }
      />
      <TooltipContent className="break-all">{title}</TooltipContent>
    </Tooltip>
  );
}

export function GameDetailFeature({
  gameId,
  initialGame,
  backLabel,
  onBack,
  onOpenBrand,
  onOpenSnapshots,
}: {
  gameId: string;
  initialGame?: InitialGameDetails;
  backLabel: string;
  onBack: () => void;
  onOpenBrand: (key: string) => void;
  /** Opens the versions of the game's Sandboxie box. */
  onOpenSnapshots: () => void;
}) {
  const { t } = useTranslation();
  const saved = usePlaytimeSaved();
  const { data, error } = useGameData();
  const { playtime: settings } = useSettingsSnapshot();
  const { busy: launching, error: launchError, notice: launchNotice, launch } = useGameLaunch(gameId);
  const current = data?.gamesById.get(gameId);
  const history = useMemo(
    () => (data && current ? initialPlaytimeHistory(data, gameId) : undefined),
    [data, current, gameId],
  );
  const game: GameState = current
    ? { status: "loaded", ...current }
    : data || error
      ? { status: "error", error: data ? "not_found" : error }
      : { status: "loading" };
  const displayed = current ?? initialGame;
  const lastGame = displayed ? { ...displayed, gameId } : null;
  const typicalMinutes = current?.typicalPlaytimeMinutes;
  const [deleted, setDeleted] = useState(false);
  const [brandDialogOpen, setBrandDialogOpen] = useState(false);
  const [thumbnailRevision, setThumbnailRevision] = useState(0);
  const [ownBox, setOwnBox] = useState(false);
  const runningGames = useRunningGames();
  const showSavedError = useDelayedNotice(saved.error);
  const showGame =
    lastGame?.gameId === gameId &&
    (game.status === "loaded" || (game.status === "loading" && initialGame !== undefined));

  async function loadOwnBox() {
    try {
      setOwnBox(await invoke<boolean>("has_own_sandboxie_box", { gameId }));
    } catch (reason) {
      console.error("Failed to check the Sandboxie box of a game:", reason);
    }
  }

  useEffect(() => {
    void loadOwnBox();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `loadOwnBox` uses only the game
  }, [gameId]);

  useEffect(() => {
    if (!showGame || deleted) setBrandDialogOpen(false);
  }, [showGame, deleted]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: number | undefined;

    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (!cancelled && payload.includes(gameId)) setThumbnailRevision((value) => value + 1);
        });
        if (cancelled) {
          void Promise.resolve()
            .then(stop)
            .catch((error: unknown) => {
              console.error("Failed to unsubscribe from game thumbnail updates:", error);
            });
          return;
        }
        unlisten = stop;
        setThumbnailRevision((value) => value + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to game thumbnail updates:", error);
        retry = window.setTimeout(() => void connect(), 10_000);
      }
    }

    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) window.clearTimeout(retry);
      if (unlisten) {
        const stop = unlisten;
        void Promise.resolve()
          .then(stop)
          .catch((error: unknown) => {
            console.error("Failed to unsubscribe from game thumbnail updates:", error);
          });
      }
    };
  }, [gameId]);

  return (
    <section className="mx-auto w-full max-w-3xl space-y-4">
      <div className="flex min-h-8 items-start justify-between gap-4">
        <BackButton label={backLabel} onBack={onBack} />
        {!deleted && lastGame?.gameId === gameId && (
          <div hidden={game.status !== "loaded"}>
            <GameSettings
              gameId={gameId}
              title={lastGame.title ?? t("games.unknownTitle")}
              onDeleted={() => setDeleted(true)}
              onLinkChanged={() => void reloadGameData()}
              onBrandChange={() => setBrandDialogOpen(true)}
              onSandboxieClosed={() => void loadOwnBox()}
            />
          </div>
        )}
      </div>
      {deleted && (
        <p role="status" className="text-sm">
          {t("games.deleted")}
        </p>
      )}
      {!deleted && lastGame?.gameId === gameId && (
        <div hidden={!showGame}>
          <div className="flex items-start gap-6">
            <div className="relative w-32 shrink-0">
              <GameThumbnail gameId={gameId} revision={String(thumbnailRevision)} />
              {runningGames.status === "loaded" && runningGames.gameIds.has(gameId) && <GameRunningBadge />}
            </div>
            <div className="min-w-0 flex-1 space-y-3">
              <GameDetailTitle title={lastGame.title ?? t("games.unknownTitle")} />
              <div className="flex flex-wrap items-start gap-x-8 gap-y-3">
                <div className="min-w-0 flex-1 basis-72 space-y-3">
                  {showGame && (
                    <GameMetadata
                      gameId={gameId}
                      initialBrand={initialGame?.initialBrand}
                      brandDialogOpen={brandDialogOpen}
                      onBrandDialogOpenChange={setBrandDialogOpen}
                      onOpenBrand={onOpenBrand}
                    />
                  )}
                  {current?.archived ? (
                    <ArchivedGameRetrieval gameId={gameId} />
                  ) : (
                    <div className="space-y-1">
                      <Button type="button" disabled={launching} onClick={() => void launch()}>
                        <Play aria-hidden="true" />
                        {t("games.launchOrShowLabel")}
                      </Button>
                      {launchNotice && (
                        <p role="status" className="text-sm text-muted-foreground">
                          {t(launchNotice)}
                        </p>
                      )}
                      {launchError && (
                        <p role="alert" className="text-sm text-destructive">
                          {t(launchError)}
                        </p>
                      )}
                    </div>
                  )}
                  {ownBox && (
                    <Button type="button" variant="outline" onClick={onOpenSnapshots}>
                      <History aria-hidden="true" />
                      {t("games.boxSnapshots.title")}
                    </Button>
                  )}
                </div>
                {current && (
                  <div className="w-56 space-y-1 tabular-nums">
                    <p className="text-lg font-semibold">
                      {t("playtime.total", { time: formatPlaytime(current.totalPlaytimeSeconds, settings, t) })}
                    </p>
                    {typicalMinutes && (
                      <>
                        <p className="text-sm text-muted-foreground">
                          {formatTypicalPlaytime(typicalMinutes, current.totalPlaytimeSeconds, t)}
                        </p>
                        <div aria-hidden="true" className="h-2 overflow-hidden rounded-full bg-muted">
                          <div
                            className="h-full bg-primary"
                            style={{
                              width: `${Math.min(100, (current.totalPlaytimeSeconds / (typicalMinutes * 60)) * 100)}%`,
                            }}
                          />
                        </div>
                      </>
                    )}
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      )}
      {(deleted || !showGame) && (
        <GameDetailTitle
          title={
            deleted && lastGame?.gameId === gameId
              ? (lastGame.title ?? t("games.unknownTitle"))
              : t("history.gameDetails")
          }
        />
      )}
      {!deleted && (
        <>
          {game.status === "error" && (
            <p role="alert" className="text-sm text-destructive">
              {t(game.error === "not_found" ? "history.gameNotFound" : "history.gameLoadError")}
            </p>
          )}
          {showSavedError && (
            <p role="alert" className="text-sm text-destructive">
              {t("history.autoUpdateError")}
            </p>
          )}
          {current && <ScreenshotGallery gameId={gameId} />}
          {(current || !data) && (
            <PlaytimeHistory
              gameId={gameId}
              saved={saved}
              initialHistory={history}
              initialSettings={settings}
              initialSavedRevision={data?.playtimeRevision}
            />
          )}
        </>
      )}
    </section>
  );
}
