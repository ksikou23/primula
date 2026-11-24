import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { PlaytimeHistory } from "../playtime/PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "../playtime/playtime";
import { usePlaytimeSaved } from "../playtime/usePlaytimeSaved";
import { ErogamescapeLink } from "./ErogamescapeLink";
import { GameSettings } from "./GameSettings";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

type GameState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; title: string | null; executablePath: string; registeredAt: string };
type TotalState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; seconds: number; settings: PlaytimeSettings };

export function GameDetailFeature({ gameId, backLabel, onBack }: {
  gameId: string;
  backLabel: string;
  onBack: () => void;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const saved = usePlaytimeSaved();
  const [gameRetry, setGameRetry] = useState(0);
  const [totalRetry, setTotalRetry] = useState(0);
  const [game, setGame] = useState<GameState>({ status: "loading" });
  const [loadedGameId, setLoadedGameId] = useState<string | null>(null);
  const [deleted, setDeleted] = useState(false);
  const [total, setTotal] = useState<TotalState>({ status: "loading" });

  useEffect(() => {
    if (deleted || !titleChanges.initialized) return;
    let cancelled = false;
    setGame((current) => current.status === "error" ? { status: "loading" } : current);
    invoke<{ title: string | null; executablePath: string; registeredAt: string }>("get_game", { gameId }).then((value) => {
      if (!cancelled) {
        setGame({ status: "loaded", ...value });
        setLoadedGameId(gameId);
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
      <Button type="button" variant="outline" size="sm" onClick={onBack}>
        <ArrowLeft aria-hidden="true" />
        {backLabel}
      </Button>
      <h1 className="break-words text-2xl font-semibold tracking-tight">
        {game.status === "loaded" ? game.title ?? t("games.unknownTitle") : t("history.gameDetails")}
      </h1>
      {deleted && <p role="status" className="text-sm">{t("games.deleted")}</p>}
      {!deleted && game.status === "loaded" && (
        <>
          <p className="break-all text-sm text-muted-foreground">{game.executablePath}</p>
          <p className="text-sm text-muted-foreground">{t("games.registeredAt", { date: game.registeredAt })}</p>
          <GameSettings gameId={gameId} title={game.title ?? t("games.unknownTitle")} onDeleted={() => setDeleted(true)} />
        </>
      )}
      {!deleted && <>
      {game.status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t(game.error === "not_found" ? "history.gameNotFound" : "history.gameLoadError")}
        </p>
      )}
      {saved.error && <p role="alert" className="text-sm text-destructive">{t("history.autoUpdateError")}</p>}
      {total.status === "loaded" ? (
        <p className="text-sm text-muted-foreground">
          {t("playtime.total", { time: formatPlaytime(total.seconds, total.settings, t) })}
        </p>
      ) : total.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">{t("history.totalLoadError")}</p>
      ) : null}
      {loadedGameId === gameId && <div hidden={game.status !== "loaded"}><ErogamescapeLink gameId={gameId} /></div>}
      <PlaytimeHistory gameId={gameId} saved={saved} />
      </>}
    </section>
  );
}
