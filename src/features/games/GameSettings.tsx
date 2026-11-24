import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { isSettingSaving, trackSettingsSave, useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { GameBackgroundMuteSettings, type GameBackgroundMuteOverride } from "./GameBackgroundMuteSettings";
import { GamePlaytimeMode } from "./GamePlaytimeMode";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import type { PlaytimeGame, PlaytimeMode } from "../playtime/playtime";

export function GameSettings({ gameId, title, onDeleted }: {
  gameId: string;
  title: string;
  onDeleted: () => void;
}) {
  const { t } = useTranslation();
  const { saving } = useSettingsSnapshot();
  const [mode, setMode] = useState<PlaytimeMode | undefined>();
  const [mute, setMute] = useState<GameBackgroundMuteOverride | undefined>();
  const [globalDelay, setGlobalDelay] = useState<number | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);
  const [muteError, setMuteError] = useState(false);
  const [globalError, setGlobalError] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const [deleteError, setDeleteError] = useState<"notFound" | "failed" | null>(null);

  useEffect(() => {
    let active = true;
    invoke<PlaytimeGame[]>("list_playtime_games").then((games) => {
      if (active) { setMode(games.find((game) => game.gameId === gameId)?.mode); setPlaytimeError(false); }
    }).catch((error: unknown) => {
      console.error("Failed to load game playtime settings:", error);
      if (active) { setMode(undefined); setPlaytimeError(true); }
    });
    invoke<GameBackgroundMuteOverride[]>("list_game_background_mute_overrides").then((games) => {
      if (active) { setMute(games.find((game) => game.gameId === gameId)); setMuteError(false); }
    }).catch((error: unknown) => {
      console.error("Failed to load game background mute settings:", error);
      if (active) { setMute(undefined); setMuteError(true); }
    });
    invoke<{ delaySeconds: number }>("get_background_mute_settings").then(({ delaySeconds }) => {
      if (active) { setGlobalDelay(delaySeconds); setGlobalError(false); }
    }).catch((error: unknown) => {
      console.error("Failed to load global background mute settings:", error);
      if (active) { setGlobalDelay(null); setGlobalError(true); }
    });
    return () => { active = false; };
  }, [gameId, saving.gamePlaytimeMode, saving.gameBackgroundMute, saving.backgroundMute]);

  async function changeMode(value: string) {
    if ((value !== "inherit" && value !== "running" && value !== "active") || isSettingSaving("gamePlaytimeMode")) return;
    const next: PlaytimeMode = value;
    if (await trackSettingsSave("gamePlaytimeMode",
      () => invoke("set_game_playtime_mode", { gameId, mode: next }),
      "playtime.gameSettingsError")) setMode(next);
  }

  async function changeMute(enabled: boolean | null) {
    if (isSettingSaving("gameBackgroundMute")) return;
    if (await trackSettingsSave("gameBackgroundMute",
      () => invoke("set_game_background_mute_enabled_override", { gameId, enabled }),
      "games.backgroundMuteSaveError")) {
      setMute((current) => current && { ...current, enabled });
    }
  }

  async function changeDelay(delaySeconds: number | null) {
    if (isSettingSaving("gameBackgroundMute") || (delaySeconds !== null
      && (!Number.isInteger(delaySeconds) || delaySeconds < 0 || delaySeconds > 60))) return false;
    const saved = await trackSettingsSave("gameBackgroundMute",
      () => invoke("set_game_background_mute_delay_override", { gameId, delaySeconds }),
      "games.backgroundMuteSaveError");
    if (saved) setMute((current) => current && { ...current, delaySeconds });
    return saved;
  }

  async function deleteGame() {
    if (deletingRef.current) return;
    deletingRef.current = true;
    setDeleting(true);
    setDeleteError(null);
    try {
      await trackErogamescapeOperation(() => invoke("delete_game", { gameId }));
      gameRegistrationEvents.dispatchEvent(new Event("change"));
      setConfirm(false);
      onDeleted();
    } catch (error) {
      if (error === "not_found") setDeleteError("notFound");
      else { console.error("Failed to delete game:", error); setDeleteError("failed"); }
    } finally {
      deletingRef.current = false;
      setDeleting(false);
    }
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-4">
      {playtimeError && <p role="alert" className="text-sm text-destructive">{t("playtime.gameSettingsError")}</p>}
      {muteError && <p role="alert" className="text-sm text-destructive">{t("games.backgroundMuteLoadError")}</p>}
      {globalError && <p role="alert" className="text-sm text-destructive">{t("games.globalBackgroundMuteLoadError")}</p>}
      <GamePlaytimeMode gameId={gameId} mode={mode} saving={Boolean(saving.gamePlaytimeMode)}
        onChange={(value) => void changeMode(value)} />
      <GameBackgroundMuteSettings settings={mute} disabled={Boolean(saving.gameBackgroundMute)}
        globalDelaySeconds={globalDelay} onEnabledChange={(value) => void changeMute(value)}
        onDelayChange={changeDelay} />
      <Button type="button" variant="outline" size="sm" aria-label={t("games.deleteGame", { title })}
        onClick={() => { setDeleteError(null); setConfirm(true); }}>
        <Trash2 aria-hidden="true" />{t("games.delete")}
      </Button>
      <AlertDialog.Root open={confirm} onOpenChange={(open) => { if (!open && !deletingRef.current) setConfirm(false); }}>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("games.deleteConfirmationTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="break-words text-sm text-muted-foreground">
              {t("games.deleteConfirmation", { title })}
            </AlertDialog.Description>
            {deleteError && <p role="alert" className="text-sm text-destructive">{t(deleteError === "notFound" ? "games.deleteNotFound" : "games.deleteError")}</p>}
            <div className="flex flex-wrap justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={deleting} />}>{t("common.cancel")}</AlertDialog.Close>
              <Button type="button" variant="destructive" disabled={deleting} onClick={() => void deleteGame()}>{t("games.delete")}</Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
