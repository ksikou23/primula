import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Menu } from "@base-ui/react/menu";
import { invoke } from "@tauri-apps/api/core";
import { Ellipsis } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { isSettingSaving, trackSettingsSave, useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import {
  GameBackgroundMuteSettings,
  type GameBackgroundMuteOverride,
  type GameBackgroundMuteSettingsHandle,
} from "./GameBackgroundMuteSettings";
import { GamePlaytimeMode } from "./GamePlaytimeMode";
import { GameSandboxieSettings } from "./GameSandboxieSettings";
import { GameLinkDialog } from "./GameLinkDialog";
import { gameRegistrationEvents } from "./gameRegistrationEvents";
import type { PlaytimeGame, PlaytimeMode } from "../playtime/playtime";

export function GameSettings({
  gameId,
  title,
  onDeleted,
  onLinkChanged,
  onBrandChange,
  onSandboxieClosed,
}: {
  gameId: string;
  title: string;
  onDeleted: () => void;
  onLinkChanged: () => void;
  onBrandChange: () => void;
  /** The Sandboxie settings were closed, perhaps after a change. */
  onSandboxieClosed: () => void;
}) {
  const { t } = useTranslation();
  const { saving } = useSettingsSnapshot();
  const [mode, setMode] = useState<PlaytimeMode | undefined>();
  const [mute, setMute] = useState<GameBackgroundMuteOverride | undefined>();
  const [globalDelay, setGlobalDelay] = useState<number | null>(null);
  const [playtimeError, setPlaytimeError] = useState(false);
  const [muteError, setMuteError] = useState(false);
  const [globalError, setGlobalError] = useState(false);
  const [dialog, setDialog] = useState<"playtime" | "mute" | "link" | "sandboxie" | null>(null);
  const muteSettings = useRef<GameBackgroundMuteSettingsHandle>(null);
  const [playtimeSaveError, setPlaytimeSaveError] = useState(false);
  const [muteSaveError, setMuteSaveError] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const [deleteError, setDeleteError] = useState<"notFound" | "failed" | null>(null);
  /** The shortcut just created, or the message why it could not be. */
  const [shortcut, setShortcut] = useState<{ created: string } | { errorKey: string } | null>(null);

  useEffect(() => {
    let active = true;
    invoke<PlaytimeGame[]>("list_playtime_games")
      .then((games) => {
        if (active) {
          setMode(games.find((game) => game.gameId === gameId)?.mode);
          setPlaytimeError(false);
        }
      })
      .catch((error: unknown) => {
        console.error("Failed to load game playtime settings:", error);
        if (active) {
          setMode(undefined);
          setPlaytimeError(true);
        }
      });
    invoke<GameBackgroundMuteOverride[]>("list_game_background_mute_overrides")
      .then((games) => {
        if (active) {
          setMute(games.find((game) => game.gameId === gameId));
          setMuteError(false);
        }
      })
      .catch((error: unknown) => {
        console.error("Failed to load game background mute settings:", error);
        if (active) {
          setMute(undefined);
          setMuteError(true);
        }
      });
    invoke<{ delaySeconds: number }>("get_background_mute_settings")
      .then(({ delaySeconds }) => {
        if (active) {
          setGlobalDelay(delaySeconds);
          setGlobalError(false);
        }
      })
      .catch((error: unknown) => {
        console.error("Failed to load global background mute settings:", error);
        if (active) {
          setGlobalDelay(null);
          setGlobalError(true);
        }
      });
    return () => {
      active = false;
    };
  }, [gameId, dialog, saving.gamePlaytimeMode, saving.gameBackgroundMute, saving.backgroundMute]);

  async function changeMode(value: string) {
    if ((value !== "inherit" && value !== "running" && value !== "active") || isSettingSaving("gamePlaytimeMode"))
      return;
    const next: PlaytimeMode = value;
    setPlaytimeSaveError(false);
    if (
      await trackSettingsSave(
        "gamePlaytimeMode",
        () => invoke("set_game_playtime_mode", { gameId, mode: next }),
        "playtime.gameSettingsError",
      )
    )
      setMode(next);
    else setPlaytimeSaveError(true);
  }

  async function changeMute(enabled: boolean | null) {
    if (isSettingSaving("gameBackgroundMute")) return;
    setMuteSaveError(false);
    if (
      await trackSettingsSave(
        "gameBackgroundMute",
        () => invoke("set_game_background_mute_enabled_override", { gameId, enabled }),
        "games.backgroundMuteSaveError",
      )
    ) {
      setMute((current) => current && { ...current, enabled });
    } else setMuteSaveError(true);
  }

  async function changeDelay(delaySeconds: number | null) {
    if (
      isSettingSaving("gameBackgroundMute") ||
      (delaySeconds !== null && (!Number.isInteger(delaySeconds) || delaySeconds < 0 || delaySeconds > 60))
    )
      return false;
    const saved = await trackSettingsSave(
      "gameBackgroundMute",
      () => invoke("set_game_background_mute_delay_override", { gameId, delaySeconds }),
      "games.backgroundMuteSaveError",
    );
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
      else {
        console.error("Failed to delete game:", error);
        setDeleteError("failed");
      }
    } finally {
      deletingRef.current = false;
      setDeleting(false);
    }
  }

  async function createShortcut() {
    try {
      const path = await invoke<string>("create_game_shortcut", { gameId });
      setShortcut({ created: path.slice(path.lastIndexOf("\\") + 1) });
    } catch (error) {
      console.error("Failed to create a game shortcut:", error);
      setShortcut({ errorKey: error === "not_found" ? "games.launchNotFound" : "games.shortcut.createError" });
    }
  }

  async function closeSettings() {
    if (dialog === "mute" && muteSettings.current && !(await muteSettings.current.saveDelay())) return;
    setDialog(null);
  }

  return (
    <>
      <Menu.Root>
        <Menu.Trigger
          render={<Button type="button" variant="outline" size="icon" aria-label={t("games.changeSettings")} />}
        >
          <Ellipsis aria-hidden="true" />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner align="end" sideOffset={4} className="z-50">
            <Menu.Popup className="min-w-52 rounded-lg border border-border bg-popover p-1 text-sm text-popover-foreground shadow-md outline-none">
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={() => setDialog("playtime")}
              >
                {t("playtime.gameMode")}
              </Menu.Item>
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={() => setDialog("mute")}
              >
                {t("games.backgroundMute.enabledLabel")}
              </Menu.Item>
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={() => setDialog("sandboxie")}
              >
                {t("games.sandboxie.title")}
              </Menu.Item>
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={() => setDialog("link")}
              >
                {t("erogamescape.linkTitle")}
              </Menu.Item>
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={onBrandChange}
              >
                {t("brands.changeBrand")}
              </Menu.Item>
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                onClick={() => void createShortcut()}
              >
                {t("games.shortcut.create")}
              </Menu.Item>
              <Menu.Separator className="my-1 h-px bg-border" />
              <Menu.Item
                className="cursor-default rounded-md px-3 py-2 text-destructive outline-none data-highlighted:bg-muted"
                onClick={() => {
                  setDeleteError(null);
                  setConfirm(true);
                }}
              >
                {t("games.delete")}
              </Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
      <Dialog.Root
        open={dialog === "playtime" || dialog === "mute"}
        onOpenChange={(open) => {
          if (!open) void closeSettings();
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">
              {t(dialog === "playtime" ? "playtime.gameMode" : "games.backgroundMute.enabledLabel")}
            </Dialog.Title>
            {dialog === "playtime" ? (
              <>
                {(playtimeError || playtimeSaveError) && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("playtime.gameSettingsError")}
                  </p>
                )}
                <GamePlaytimeMode
                  gameId={gameId}
                  mode={mode}
                  saving={Boolean(saving.gamePlaytimeMode)}
                  onChange={(value) => void changeMode(value)}
                />
              </>
            ) : (
              <>
                {muteError && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("games.backgroundMuteLoadError")}
                  </p>
                )}
                {muteSaveError && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("games.backgroundMuteSaveError")}
                  </p>
                )}
                {globalError && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("games.globalBackgroundMuteLoadError")}
                  </p>
                )}
                <GameBackgroundMuteSettings
                  ref={muteSettings}
                  settings={mute}
                  disabled={Boolean(saving.gameBackgroundMute)}
                  globalDelaySeconds={globalDelay}
                  onEnabledChange={(value) => void changeMute(value)}
                  onDelayChange={changeDelay}
                />
              </>
            )}
            <div className="flex justify-end">
              <Button
                type="button"
                variant="outline"
                onPointerDown={(event) => event.preventDefault()}
                onClick={() => void closeSettings()}
              >
                {t("common.close")}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
      {dialog === "link" && (
        <GameLinkDialog
          gameId={gameId}
          onChanged={onLinkChanged}
          onClose={() => {
            setDialog(null);
            onLinkChanged();
          }}
        />
      )}
      {dialog === "sandboxie" && (
        <GameSandboxieSettings
          gameId={gameId}
          onClose={() => {
            setDialog(null);
            onSandboxieClosed();
          }}
        />
      )}
      <AlertDialog.Root
        open={shortcut !== null}
        onOpenChange={(open) => {
          if (!open) setShortcut(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("games.shortcut.create")}</AlertDialog.Title>
            <AlertDialog.Description
              className={`break-words text-sm ${shortcut && "errorKey" in shortcut ? "text-destructive" : "text-muted-foreground"}`}
            >
              {shortcut &&
                ("created" in shortcut
                  ? t("games.shortcut.created", { name: shortcut.created })
                  : t(shortcut.errorKey))}
            </AlertDialog.Description>
            <div className="flex justify-end">
              <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                {t("common.close")}
              </AlertDialog.Close>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
      <AlertDialog.Root
        open={confirm}
        onOpenChange={(open) => {
          if (!open && !deletingRef.current) setConfirm(false);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t("games.deleteConfirmationTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="break-words text-sm text-muted-foreground">
              {t("games.deleteConfirmation", { title })}
            </AlertDialog.Description>
            {deleteError && (
              <p role="alert" className="text-sm text-destructive">
                {t(deleteError === "notFound" ? "games.deleteNotFound" : "games.deleteError")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={deleting} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button type="button" variant="destructive" disabled={deleting} onClick={() => void deleteGame()}>
                {t("games.delete")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
