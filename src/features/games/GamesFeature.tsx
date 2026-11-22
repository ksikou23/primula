import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { isSettingSaving, trackSettingsSave, useSettingsSnapshot } from "@/settings";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import { GamePlaytimeMode } from "./GamePlaytimeMode";
import type { PlaytimeGame, PlaytimeMode, PlaytimeSettings } from "../playtime/playtime";

type Game = {
  gameId: string;
  title: string;
  executablePath: string;
  registeredAt: string;
};

type GamesState =
  | { status: "loading" }
  | { status: "error"; unsupported: boolean }
  | { status: "loaded"; games: Game[] };

export function GamesFeature({ onOpenGame }: { onOpenGame: (gameId: string) => void }) {
  const { t } = useTranslation();
  const [state, setState] = useState<GamesState>({ status: "loading" });
  const [selectedGame, setSelectedGame] = useState<Game | null>(null);
  const [deleteError, setDeleteError] = useState<"notFound" | "failed" | null>(null);
  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const deletedGameIdsRef = useRef(new Set<string>());
  const [deleted, setDeleted] = useState(false);
  const [playtimeGames, setPlaytimeGames] = useState<PlaytimeGame[] | null>(null);
  const [playtimeSettings, setPlaytimeSettings] = useState<PlaytimeSettings | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);
  const { saving } = useSettingsSnapshot();
  const savingMode = Boolean(saving.gamePlaytimeMode);

  useEffect(() => {
    let cancelled = false;
    let requestId = 0;
    function loadGames() {
      const currentRequest = ++requestId;
      invoke<Game[]>("list_games")
        .then((games) => {
          if (!cancelled && currentRequest === requestId) {
            setState({
              status: "loaded",
              games: games.filter((game) => !deletedGameIdsRef.current.has(game.gameId)),
            });
          }
        })
        .catch((error: unknown) => {
          if (!cancelled && currentRequest === requestId) {
            if (error !== "unsupported_platform") {
              console.error("Failed to retrieve games:", error);
            }
            setState({ status: "error", unsupported: error === "unsupported_platform" });
          }
        });
      Promise.all([
        invoke<PlaytimeGame[]>("list_playtime_games"),
        invoke<PlaytimeSettings>("get_playtime_settings"),
      ]).then(([values, settings]) => {
        if (!cancelled && currentRequest === requestId) {
          setPlaytimeGames(values);
          setPlaytimeSettings(settings);
          setPlaytimeError(false);
        }
      }).catch((error: unknown) => {
        if (!cancelled && currentRequest === requestId) {
          console.error("Failed to load game playtime settings:", error);
          setPlaytimeError(true);
          setPlaytimeGames(null);
          setPlaytimeSettings(null);
        }
      });
    }

    gameRegistrationEvents.addEventListener("change", loadGames);
    loadGames();
    return () => {
      cancelled = true;
      gameRegistrationEvents.removeEventListener("change", loadGames);
    };
  }, [savingMode]);

  async function changePlaytimeMode(gameId: string, value: string) {
    if ((value !== "inherit" && value !== "running" && value !== "active") || isSettingSaving("gamePlaytimeMode")) {
      return;
    }
    const mode: PlaytimeMode = value;
    setPlaytimeError(false);
    if (await trackSettingsSave(
      "gamePlaytimeMode",
      () => invoke("set_game_playtime_mode", { gameId, mode }),
      "playtime.gameSettingsError",
    )) {
      setPlaytimeGames((current) => current?.map((game) => game.gameId === gameId ? { ...game, mode } : game) ?? null);
    }
  }

  async function deleteGame() {
    if (!selectedGame || deletingRef.current) {
      return;
    }
    deletingRef.current = true;
    setDeleting(true);
    setDeleteError(null);
    try {
      await invoke("delete_game", { gameId: selectedGame.gameId });
      deletedGameIdsRef.current.add(selectedGame.gameId);
      setState((current) =>
        current.status === "loaded"
          ? {
              status: "loaded",
              games: current.games.filter((game) => game.gameId !== selectedGame.gameId),
            }
          : current
      );
      setSelectedGame(null);
      setDeleted(true);
    } catch (error) {
      if (error === "not_found") {
        setDeleteError("notFound");
      } else {
        console.error("Failed to delete game:", error);
        setDeleteError("failed");
      }
    } finally {
      deletingRef.current = false;
      setDeleting(false);
    }
  }

  return (
    <section className="mx-auto w-full max-w-3xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">{t("games.title")}</h1>
      {deleted && (
        <p role="status" className="text-sm">{t("games.deleted")}</p>
      )}
      {playtimeError && <p role="alert" className="text-sm text-destructive">{t("playtime.gameSettingsError")}</p>}
      {state.status === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("games.loading")}
        </p>
      ) : state.status === "error" ? (
        <p role="alert" className="text-sm text-destructive">
          {t(state.unsupported ? "games.unsupportedPlatform" : "games.loadError")}
        </p>
      ) : state.games.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("games.empty")}</p>
      ) : (
        <ul className="space-y-2">
          {state.games.map((game) => (
            <li
              key={game.gameId}
              className="flex items-start justify-between gap-4 rounded-lg border border-border bg-card p-4 text-card-foreground"
            >
              <div className="min-w-0 flex-1 space-y-1">
                <button type="button" className="break-words text-left text-lg font-semibold underline-offset-4 hover:underline focus-visible:underline"
                  onClick={() => onOpenGame(game.gameId)}>{game.title}</button>
                <p className="break-all text-sm text-muted-foreground">
                  {game.executablePath}
                </p>
                <p className="text-sm text-muted-foreground">
                  {t("games.registeredAt", { date: game.registeredAt })}
                </p>
                {playtimeGames && playtimeSettings && (
                  <GamePlaytimeMode
                    gameId={game.gameId}
                    mode={playtimeGames.find((item) => item.gameId === game.gameId)?.mode}
                    settings={playtimeSettings}
                    saving={savingMode}
                    onChange={(value) => void changePlaytimeMode(game.gameId, value)}
                  />
                )}
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                aria-label={t("games.deleteGame", { title: game.title })}
                onClick={() => {
                  setDeleteError(null);
                  setDeleted(false);
                  setSelectedGame(game);
                }}
              >
                <Trash2 aria-hidden="true" />
                {t("games.delete")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <AlertDialog.Root
        open={selectedGame !== null}
        onOpenChange={(open) => {
          if (!open && !deletingRef.current) {
            setSelectedGame(null);
          }
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t("games.deleteConfirmationTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="break-words text-sm text-muted-foreground">
              {t("games.deleteConfirmation", { title: selectedGame?.title })}
            </AlertDialog.Description>
            {deleteError && (
              <p role="alert" className="text-sm text-destructive">
                {t(deleteError === "notFound" ? "games.deleteNotFound" : "games.deleteError")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <AlertDialog.Close
                render={<Button type="button" variant="outline" disabled={deleting} />}
              >
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="destructive"
                disabled={deleting}
                onClick={() => void deleteGame()}
              >
                {t("games.delete")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
