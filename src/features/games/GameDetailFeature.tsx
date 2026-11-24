import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ArrowLeft, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { PlaytimeHistory } from "../playtime/PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "../playtime/playtime";
import { usePlaytimeSaved } from "../playtime/usePlaytimeSaved";
import { ErogamescapeLink } from "./ErogamescapeLink";
import { GameSettings } from "./GameSettings";
import { GameThumbnail } from "./GameThumbnail";
import { useGameLaunch } from "./useGameLaunch";
import { useGameTitlesChanged } from "./useGameTitlesChanged";
import { GameBrand } from "../brands/GameBrand";

export type GameDetails = { title: string | null; executablePath: string; linkedId: number | null };
type GameState = { status: "loading" } | { status: "error"; error: unknown } |
  ({ status: "loaded" } & GameDetails);
type TotalState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; seconds: number; settings: PlaytimeSettings };

export function GameDetailFeature({ gameId, initialGame, backLabel, onBack }: {
  gameId: string;
  initialGame?: GameDetails;
  backLabel: string;
  onBack: () => void;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const saved = usePlaytimeSaved();
  const { busy: launching, error: launchError, launch } = useGameLaunch(gameId);
  const [gameRetry, setGameRetry] = useState(0);
  const [totalRetry, setTotalRetry] = useState(0);
  const [game, setGame] = useState<GameState>({ status: "loading" });
  const [lastGame, setLastGame] = useState<(GameDetails & { gameId: string }) | null>(
    () => initialGame ? { ...initialGame, gameId } : null,
  );
  const [deleted, setDeleted] = useState(false);
  const [total, setTotal] = useState<TotalState>({ status: "loading" });
  const [linkRevision, setLinkRevision] = useState(0);
  const [thumbnailRevision, setThumbnailRevision] = useState(0);
  const showSavedError = useDelayedNotice(saved.error);
  const showGame = lastGame?.gameId === gameId &&
    (game.status === "loaded" || (game.status === "loading" && initialGame !== undefined));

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
      <div className="flex items-start justify-between gap-4">
        <Button type="button" variant="outline" size="sm" onClick={onBack}>
          <ArrowLeft aria-hidden="true" />
          {backLabel}
        </Button>
        {!deleted && lastGame?.gameId === gameId && <div hidden={game.status !== "loaded"}>
          <GameSettings gameId={gameId} title={lastGame.title ?? t("games.unknownTitle")}
            onDeleted={() => setDeleted(true)} onLinkChanged={() => setLinkRevision((value) => value + 1)} />
        </div>}
      </div>
      {deleted && <p role="status" className="text-sm">{t("games.deleted")}</p>}
      {!deleted && lastGame?.gameId === gameId && (
        <div hidden={!showGame}>
          <div className="flex flex-wrap items-start gap-4">
            <div className="w-32 shrink-0">
              <GameThumbnail gameId={gameId} revision={String(thumbnailRevision)} />
            </div>
            <div className="min-w-0 flex-1 basis-40 space-y-3">
              <h1 className="break-words text-2xl font-semibold tracking-tight">{lastGame.title ?? t("games.unknownTitle")}</h1>
              <p className="break-all text-sm text-muted-foreground">{lastGame.executablePath}</p>
              {showGame && <ErogamescapeLink gameId={gameId} revision={linkRevision}
                initialLinkedId={lastGame.linkedId} />}
              {showGame && <GameBrand gameId={gameId} revision={linkRevision} />}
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
      {(deleted || !showGame) && <h1 className="break-words text-2xl font-semibold tracking-tight">
        {deleted && lastGame?.gameId === gameId ? lastGame.title ?? t("games.unknownTitle") : t("history.gameDetails")}
      </h1>}
      {!deleted && <>
      {game.status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t(game.error === "not_found" ? "history.gameNotFound" : "history.gameLoadError")}
        </p>
      )}
      {showSavedError && <p role="alert" className="text-sm text-destructive">{t("history.autoUpdateError")}</p>}
      {total.status === "loaded" ? (
        <p className="text-sm text-muted-foreground">
          {t("playtime.total", { time: formatPlaytime(total.seconds, total.settings, t) })}
        </p>
      ) : total.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">{t("history.totalLoadError")}</p>
      ) : null}
      <PlaytimeHistory gameId={gameId} saved={saved} />
      </>}
    </section>
  );
}
