import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { isSettingSaving, trackSettingsSave, useSettingsSnapshot } from "@/settings";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import {
  GameBackgroundMuteSettings,
  type GameBackgroundMuteOverride,
} from "./GameBackgroundMuteSettings";
import { GamePlaytimeMode } from "./GamePlaytimeMode";
import type { PlaytimeGame, PlaytimeMode } from "../playtime/playtime";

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
  const [playtimeError, setPlaytimeError] = useState(false);
  const [backgroundMuteOverrides, setBackgroundMuteOverrides] =
    useState<GameBackgroundMuteOverride[] | null>(null);
  const [backgroundMuteError, setBackgroundMuteError] = useState(false);
  const [globalMuteDelaySeconds, setGlobalMuteDelaySeconds] = useState<number | null>(null);
  const [globalMuteSettingsError, setGlobalMuteSettingsError] = useState(false);
  const { saving } = useSettingsSnapshot();
  const savingMode = Boolean(saving.gamePlaytimeMode);
  const savingBackgroundMute = Boolean(saving.gameBackgroundMute);
  const savingGlobalBackgroundMute = Boolean(saving.backgroundMute);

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
      invoke<PlaytimeGame[]>("list_playtime_games").then((values) => {
        if (!cancelled && currentRequest === requestId) {
          setPlaytimeGames(values);
          setPlaytimeError(false);
        }
      }).catch((error: unknown) => {
        if (!cancelled && currentRequest === requestId) {
          console.error("Failed to load game playtime settings:", error);
          setPlaytimeError(true);
          setPlaytimeGames(null);
        }
      });
      invoke<GameBackgroundMuteOverride[]>("list_game_background_mute_overrides")
        .then((values) => {
          if (!cancelled && currentRequest === requestId) {
            setBackgroundMuteOverrides(values);
            setBackgroundMuteError(false);
          }
        })
        .catch((error: unknown) => {
          if (!cancelled && currentRequest === requestId) {
            if (error !== "unsupported_platform") {
              console.error("Failed to load game background mute settings:", error);
              setBackgroundMuteError(true);
            }
            setBackgroundMuteOverrides(null);
          }
        });
    }

    gameRegistrationEvents.addEventListener("change", loadGames);
    loadGames();
    return () => {
      cancelled = true;
      gameRegistrationEvents.removeEventListener("change", loadGames);
    };
  }, [savingMode, savingBackgroundMute]);

  useEffect(() => {
    if (savingGlobalBackgroundMute) return;
    let cancelled = false;
    invoke<{ delaySeconds: number }>("get_background_mute_settings")
      .then(({ delaySeconds }) => {
        if (!cancelled) {
          setGlobalMuteDelaySeconds(delaySeconds);
          setGlobalMuteSettingsError(false);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to load global background mute settings:", error);
          setGlobalMuteDelaySeconds(null);
          setGlobalMuteSettingsError(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [savingGlobalBackgroundMute]);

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

  async function changeGameMuteEnabled(gameId: string, enabled: boolean | null) {
    if (isSettingSaving("gameBackgroundMute")) {
      return;
    }
    if (await trackSettingsSave(
      "gameBackgroundMute",
      () => invoke("set_game_background_mute_enabled_override", { gameId, enabled }),
      "games.backgroundMuteSaveError",
    )) {
      setBackgroundMuteOverrides((current) =>
        current?.map((settings) =>
          settings.gameId === gameId ? { ...settings, enabled } : settings
        ) ?? null
      );
    }
  }

  async function changeGameMuteDelay(gameId: string, delaySeconds: number | null) {
    if (
      isSettingSaving("gameBackgroundMute")
      || (delaySeconds !== null && (
        !Number.isInteger(delaySeconds) || delaySeconds < 0 || delaySeconds > 60
      ))
    ) {
      return false;
    }
    const saved = await trackSettingsSave(
      "gameBackgroundMute",
      () => invoke("set_game_background_mute_delay_override", { gameId, delaySeconds }),
      "games.backgroundMuteSaveError",
    );
    if (saved) {
      setBackgroundMuteOverrides((current) =>
        current?.map((settings) =>
          settings.gameId === gameId ? { ...settings, delaySeconds } : settings
        ) ?? null
      );
    }
    return saved;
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
      {backgroundMuteError && (
        <p role="alert" className="text-sm text-destructive">
          {t("games.backgroundMuteLoadError")}
        </p>
      )}
      {globalMuteSettingsError && (
        <p role="alert" className="text-sm text-destructive">
          {t("games.globalBackgroundMuteLoadError")}
        </p>
      )}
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
                {playtimeGames && (
                  <GamePlaytimeMode
                    gameId={game.gameId}
                    mode={playtimeGames.find((item) => item.gameId === game.gameId)?.mode}
                    saving={savingMode}
                    onChange={(value) => void changePlaytimeMode(game.gameId, value)}
                  />
                )}
                {backgroundMuteOverrides && (
                  <GameBackgroundMuteSettings
                    settings={backgroundMuteOverrides.find(
                      (item) => item.gameId === game.gameId
                    )}
                    disabled={savingBackgroundMute}
                    globalDelaySeconds={globalMuteDelaySeconds}
                    onEnabledChange={(value) =>
                      void changeGameMuteEnabled(game.gameId, value)
                    }
                    onDelayChange={(value) =>
                      changeGameMuteDelay(game.gameId, value)
                    }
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
