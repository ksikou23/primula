import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { PlaytimeHistory } from "../playtime/PlaytimeHistory";
import { formatPlaytime, type PlaytimeSettings } from "../playtime/playtime";

type GameState = { status: "loading" } | { status: "error"; error: unknown } |
  { status: "loaded"; title: string };
type TotalState = { status: "loading" } | { status: "error" } |
  { status: "loaded"; seconds: number; settings: PlaytimeSettings };

export function GameDetailFeature({ gameId, backLabel, onBack }: {
  gameId: string;
  backLabel: string;
  onBack: () => void;
}) {
  const { t } = useTranslation();
  const [refresh, setRefresh] = useState(0);
  const [game, setGame] = useState<GameState>({ status: "loading" });
  const [total, setTotal] = useState<TotalState>({ status: "loading" });

  useEffect(() => {
    let cancelled = false;
    invoke<{ title: string }>("get_game", { gameId }).then((value) => {
      if (!cancelled) setGame({ status: "loaded", title: value.title });
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load game details:", error);
        setGame({ status: "error", error });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, refresh]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      invoke<number>("get_game_total_playtime", { gameId }),
      invoke<PlaytimeSettings>("get_playtime_settings"),
    ]).then(([seconds, settings]) => {
      if (!cancelled) setTotal({ status: "loaded", seconds, settings });
    }).catch((error: unknown) => {
      if (!cancelled) {
        console.error("Failed to load total playtime:", error);
        setTotal({ status: "error" });
      }
    });
    return () => { cancelled = true; };
  }, [gameId, refresh]);

  return (
    <section className="mx-auto w-full max-w-3xl space-y-6">
      <Button type="button" variant="outline" size="sm" onClick={onBack}>
        <ArrowLeft aria-hidden="true" />
        {backLabel}
      </Button>
      <h1 className="break-words text-2xl font-semibold tracking-tight">
        {game.status === "loaded" ? game.title : t("history.gameDetails")}
      </h1>
      {game.status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t(game.error === "not_found" ? "history.gameNotFound" : "history.gameLoadError")}
        </p>
      )}
      {total.status === "loaded" ? (
        <p className="text-sm text-muted-foreground">
          {t("playtime.total", { time: formatPlaytime(total.seconds, total.settings, t) })}
        </p>
      ) : total.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">{t("history.totalLoadError")}</p>
      ) : null}
      <PlaytimeHistory gameId={gameId} onRefresh={() => setRefresh((value) => value + 1)} />
    </section>
  );
}
