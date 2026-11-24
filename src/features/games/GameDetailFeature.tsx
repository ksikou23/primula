import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ArrowLeft, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PlaytimeHistory } from "../playtime/PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "../playtime/playtime";
import { usePlaytimeSaved } from "../playtime/usePlaytimeSaved";
import type { InitialGameBrand } from "../brands/brands";
import { GameSettings } from "./GameSettings";
import { GameMetadata } from "./GameMetadata";
import { GameRunningBadge } from "./GameRunningBadge";
import { GameThumbnail } from "./GameThumbnail";
import { watchRunningGames, type RunningGamesStatus } from "./runningGames";
import { useGameLaunch } from "./useGameLaunch";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

export type GameDetails = { title: string | null; executablePath: string; linkedId: number | null };
export type InitialGameDetails = GameDetails & { initialBrand?: InitialGameBrand; initialRunning?: boolean };
type GameState = { status: "loading" } | { status: "error"; error: unknown } |
  ({ status: "loaded" } & GameDetails);
type TotalState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; seconds: number; settings: PlaytimeSettings };

function GameDetailTitle({ title }: { title: string }) {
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

  return <Tooltip open={open} onOpenChange={(value) => {
    const heading = titleRef.current;
    setOpen(value && heading !== null && heading.scrollHeight > heading.clientHeight);
  }}>
    <TooltipTrigger render={<h1 ref={titleRef} tabIndex={truncated ? 0 : undefined}
      className="line-clamp-2 break-words text-2xl font-semibold tracking-tight focus-visible:outline-2 focus-visible:outline-ring">{title}</h1>} />
    <TooltipContent className="break-all">{title}</TooltipContent>
  </Tooltip>;
}

export function GameDetailFeature({ gameId, initialGame, backLabel, onBack, onOpenBrand }: {
  gameId: string;
  initialGame?: InitialGameDetails;
  backLabel: string;
  onBack: () => void;
  onOpenBrand: (key: string) => void;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const saved = usePlaytimeSaved();
  const { busy: launching, error: launchError, launch } = useGameLaunch(gameId);
  const [gameRetry, setGameRetry] = useState(0);
  const [totalRetry, setTotalRetry] = useState(0);
  const [game, setGame] = useState<GameState>({ status: "loading" });
  const [lastGame, setLastGame] = useState<(GameDetails & { gameId: string; initialBrand?: InitialGameBrand }) | null>(
    () => initialGame ? { ...initialGame, gameId } : null,
  );
  const [deleted, setDeleted] = useState(false);
  const [total, setTotal] = useState<TotalState>({ status: "loading" });
  const [linkRevision, setLinkRevision] = useState(0);
  const [brandDialogOpen, setBrandDialogOpen] = useState(false);
  const [thumbnailRevision, setThumbnailRevision] = useState(0);
  const [runningGames, setRunningGames] = useState<RunningGamesStatus>(() =>
    initialGame?.initialRunning === undefined ? { status: "loading" } :
      { status: "loaded", gameIds: new Set(initialGame.initialRunning ? [gameId] : []) },
  );
  const showSavedError = useDelayedNotice(saved.error);
  const showGame = lastGame?.gameId === gameId &&
    (game.status === "loaded" || (game.status === "loading" && initialGame !== undefined));

  useEffect(() => watchRunningGames(setRunningGames), []);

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
          void Promise.resolve().then(stop).catch((error: unknown) => {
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
        void Promise.resolve().then(stop).catch((error: unknown) => {
          console.error("Failed to unsubscribe from game thumbnail updates:", error);
        });
      }
    };
  }, [gameId]);

  useEffect(() => {
    if (deleted || !titleChanges.initialized) return;
    let cancelled = false;
    setGame((current) => current.status === "error" ? { status: "loading" } : current);
    invoke<GameDetails>("get_game", { gameId }).then((value) => {
      if (!cancelled) {
        setGame({ status: "loaded", ...value });
        setLastGame({ ...value, gameId });
      }
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load game details:", error);
        setGame({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, gameRetry, deleted, titleChanges.initialized, titleChanges.revision]);

  useEffect(() => {
    if (deleted || !saved.initialized) return;
    let cancelled = false;
    setTotal((current) => current.status === "error" ? { status: "loading" } : current);
    Promise.all([
      invoke<number>("get_game_total_playtime", { gameId }),
      invoke<PlaytimeSettings>("get_playtime_settings"),
    ]).then(([seconds, settings]) => {
      if (!cancelled) setTotal({ status: "loaded", seconds, settings });
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load total playtime:", error);
        setTotal({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, saved.initialized, saved.revision, totalRetry, deleted]);

  useEffect(() => {
    if (deleted || game.status !== "error" || game.error === "not_found" || game.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => setGameRetry((value) => value + 1), 10_000);
    return () => window.clearTimeout(timer);
  }, [game, deleted]);

  useEffect(() => {
    if (deleted || total.status !== "error" || total.error === "not_found" || total.error === "unsupported_platform") return;
    const timer = window.setTimeout(() => setTotalRetry((value) => value + 1), 10_000);
    return () => window.clearTimeout(timer);
  }, [total, deleted]);

  return (
    <section className="mx-auto w-full max-w-3xl space-y-6">
      <div className="flex min-h-8 items-start justify-between gap-4">
        <Button type="button" variant="outline" size="sm" onClick={onBack}>
          <ArrowLeft aria-hidden="true" />
          {backLabel}
        </Button>
        {!deleted && lastGame?.gameId === gameId && <div hidden={game.status !== "loaded"}>
          <GameSettings gameId={gameId} title={lastGame.title ?? t("games.unknownTitle")}
            onDeleted={() => setDeleted(true)} onLinkChanged={() => setLinkRevision((value) => value + 1)}
            onBrandChange={() => setBrandDialogOpen(true)} />
        </div>}
      </div>
      {deleted && <p role="status" className="text-sm">{t("games.deleted")}</p>}
      {!deleted && lastGame?.gameId === gameId && (
        <div hidden={!showGame}>
          <div className="flex flex-wrap items-start gap-4">
            <div className="relative w-40 shrink-0">
              <GameThumbnail gameId={gameId} revision={String(thumbnailRevision)} />
              {runningGames.status === "loaded" && runningGames.gameIds.has(gameId) && <GameRunningBadge />}
            </div>
            <div className="min-w-0 flex-1 basis-40 space-y-3">
              <GameDetailTitle title={lastGame.title ?? t("games.unknownTitle")} />
              {showGame && <GameMetadata gameId={gameId} revision={linkRevision}
                executablePath={lastGame.executablePath} initialLinkedId={lastGame.linkedId}
                initialBrand={lastGame.initialBrand}
                brandDialogOpen={brandDialogOpen} onBrandDialogOpenChange={setBrandDialogOpen}
                onOpenBrand={onOpenBrand} />}
              <div className="space-y-1">
                <Button type="button" disabled={launching} onClick={() => void launch()}>
                  <Play aria-hidden="true" />
                  {t("games.launchOrShowLabel")}
                </Button>
                {launchError && <p role="alert" className="text-sm text-destructive">{t(launchError)}</p>}
              </div>
            </div>
          </div>
        </div>
      )}
      {(deleted || !showGame) && <GameDetailTitle title={
        deleted && lastGame?.gameId === gameId ? lastGame.title ?? t("games.unknownTitle") : t("history.gameDetails")
      } />}
      {!deleted && <>
      {game.status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t(game.error === "not_found" ? "history.gameNotFound" : "history.gameLoadError")}
        </p>
      )}
      {showSavedError && <p role="alert" className="text-sm text-destructive">{t("history.autoUpdateError")}</p>}
      <div className="min-h-5 text-sm">
        {total.status === "loaded" ? (
          <p className="text-muted-foreground">
            {t("playtime.total", { time: formatPlaytime(total.seconds, total.settings, t) })}
          </p>
        ) : total.status === "error" ? (
          <p role="alert" className="text-destructive">{t("history.totalLoadError")}</p>
        ) : null}
      </div>
      <PlaytimeHistory gameId={gameId} saved={saved} />
      </>}
    </section>
  );
}
