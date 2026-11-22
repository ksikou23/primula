import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { GameThumbnail } from "./GameThumbnail";
import { gameRegistrationEvents } from "./gameRegistrationEvents";

type Game = {
  gameId: string;
  title: string;
};

type GamesState =
  | { status: "loading" }
  | { status: "error"; unsupported: boolean }
  | { status: "loaded"; games: Game[] };

export function GamesFeature({ onOpenGame }: { onOpenGame: (gameId: string) => void }) {
  const { t } = useTranslation();
  const [state, setState] = useState<GamesState>({ status: "loading" });
  const [thumbnailRevisions, setThumbnailRevisions] = useState<Record<string, number>>({});
  const [thumbnailResync, setThumbnailResync] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let requestId = 0;
    let unlisten: UnlistenFn | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let failed = false;
    function disconnect(stop: UnlistenFn) {
      void Promise.resolve().then(stop).catch((error: unknown) => {
        console.error("Failed to unsubscribe from thumbnail updates:", error);
      });
    }
    function loadGames() {
      const currentRequest = ++requestId;
      invoke<Game[]>("list_games")
        .then((games) => {
          if (!cancelled && currentRequest === requestId) setState({ status: "loaded", games });
        })
        .catch((error: unknown) => {
          if (!cancelled && currentRequest === requestId) {
            if (error !== "unsupported_platform") console.error("Failed to retrieve games:", error);
            setState({ status: "error", unsupported: error === "unsupported_platform" });
          }
        });
    }
    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          setThumbnailRevisions((current) => {
            const next = { ...current };
            for (const id of payload) next[id] = (next[id] ?? 0) + 1;
            return next;
          });
        });
        if (cancelled) {
          disconnect(stop);
          return;
        }
        unlisten = stop;
        if (failed) setThumbnailResync((current) => current + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to thumbnail updates:", error);
        failed = true;
        retry = setTimeout(() => void connect(), 10_000);
      }
      if (!cancelled) loadGames();
    }
    gameRegistrationEvents.addEventListener("change", loadGames);
    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) clearTimeout(retry);
      if (unlisten) disconnect(unlisten);
      gameRegistrationEvents.removeEventListener("change", loadGames);
    };
  }, []);

  return (
    <section className="mx-auto w-full max-w-6xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">{t("games.title")}</h1>
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">{t("games.loading")}</p>
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.unsupported ? "games.unsupportedPlatform" : "games.loadError")}
        </p>
      ) : state.games.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("games.empty")}</p>
      ) : (
        <ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5">
          {state.games.map((game) => (
            <li key={game.gameId}>
              <button type="button" className="w-full space-y-2 rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring"
                onClick={() => onOpenGame(game.gameId)}>
                <GameThumbnail gameId={game.gameId} revision={`${thumbnailResync}-${thumbnailRevisions[game.gameId] ?? 0}`} />
                <span className="line-clamp-3 break-words font-medium">{game.title}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
