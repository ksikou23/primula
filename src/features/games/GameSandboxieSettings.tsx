import { useEffect, useId, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { refreshSandboxieSettings, trackSettingsSave, useSettingsSnapshot } from "@/settings";
import { boxInstallErrorKey } from "./boxInstall";
import { BoxFileReplacement } from "./BoxFileReplacement";
import { BoxRename } from "./BoxRename";
import { ChangeExecutableDialog } from "./ChangeExecutableDialog";

type GameSandboxieSettings = {
  enabled: boolean;
  boxName: string | null;
  virtualExecutablePath: string;
};

export function GameSandboxieSettings({ gameId, onClose }: { gameId: string; onClose: () => void }) {
  const { t } = useTranslation();
  const { sandboxie, saving } = useSettingsSnapshot();
  const [settings, setSettings] = useState<GameSandboxieSettings | null>(null);
  const [enabled, setEnabled] = useState(false);
  const [inherit, setInherit] = useState(true);
  const [boxName, setBoxName] = useState("");
  /** The boxes Sandboxie has, or null until they are read or if they cannot be. */
  const [boxes, setBoxes] = useState<string[] | null>(null);
  const [path, setPath] = useState("");
  const [loadError, setLoadError] = useState(false);
  const [globalError, setGlobalError] = useState(false);
  const [error, setError] = useState<"path" | "box" | "save" | "show" | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [outdated, setOutdated] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [showing, setShowing] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [replacing, setReplacing] = useState(false);
  const [runError, setRunError] = useState<string | null>(null);
  const enabledId = useId();
  const inheritId = useId();
  const boxId = useId();
  const boxDescriptionId = useId();
  const boxErrorId = useId();
  const pathId = useId();
  const busy = Boolean(saving.gameSandboxie) || showing;
  const saved = useRef<GameSandboxieSettings | null>(null);
  const pending = useRef<Promise<boolean>>(Promise.resolve(true));
  const failedFields = useRef(new Set<keyof GameSandboxieSettings>());
  const closing = useRef(false);
  const outdatedRef = useRef(false);

  useEffect(() => {
    let active = true;
    invoke<GameSandboxieSettings>("get_game_sandboxie_settings", { gameId })
      .then((value) => {
        if (!active) return;
        saved.current = value;
        setSettings(value);
        setEnabled(value.enabled);
        setInherit(value.boxName === null);
        setBoxName(value.boxName ?? "");
        setPath(value.virtualExecutablePath);
      })
      .catch((reason: unknown) => {
        console.error("Failed to load game Sandboxie settings:", reason);
        if (active) setLoadError(true);
      });
    void loadBoxes();
    if (!sandboxie)
      void refreshSandboxieSettings().then((ok) => {
        if (active) setGlobalError(!ok);
      });
    return () => {
      active = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the shared settings are only fetched on opening
  }, [gameId]);

  async function loadBoxes() {
    try {
      setBoxes(await invoke<string[]>("list_sandboxie_boxes"));
    } catch (reason) {
      console.error("Failed to list the Sandboxie boxes:", reason);
      setBoxes(null);
    }
  }

  const sameBox = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  const defaultBox = sandboxie?.defaultBox ?? "DefaultBox";
  const chosenBox = boxes?.find((name) => sameBox(name, boxName)) ?? boxName;
  const boxMissing = !inherit && boxName !== "" && boxes !== null && !boxes.includes(chosenBox);
  // Sandboxie uses the default box for other programs too.
  const renamable = !inherit && boxes !== null && boxes.includes(chosenBox) && !sameBox(boxName, defaultBox);

  function boxRenamed(name: string) {
    if (saved.current) {
      saved.current = { ...saved.current, boxName: name };
      setSettings(saved.current);
    }
    setBoxName(name);
    void loadBoxes();
  }

  function recordSave(change: Partial<GameSandboxieSettings>, succeeded: boolean) {
    const fields: (keyof GameSandboxieSettings)[] = ["enabled", "boxName", "virtualExecutablePath"];
    for (const field of fields) {
      if (!(field in change)) continue;
      if (succeeded) failedFields.current.delete(field);
      else failedFields.current.add(field);
    }
    const failed = failedFields.current.size > 0;
    setSaveFailed(failed);
    if (!failed) setError((current) => (current === "save" ? null : current));
  }

  function saveChange(change: Partial<GameSandboxieSettings>): Promise<boolean> {
    const operation = pending.current
      .then(async () => {
        if (!saved.current || outdatedRef.current) return false;
        const next = { ...saved.current, ...change };
        if (
          next.enabled === saved.current.enabled &&
          next.boxName === saved.current.boxName &&
          next.virtualExecutablePath === saved.current.virtualExecutablePath
        ) {
          recordSave(change, true);
          return true;
        }
        let changed = false;
        const expectedEnabled = saved.current.enabled;
        const ok = await trackSettingsSave(
          "gameSandboxie",
          async () => {
            try {
              await invoke("set_game_sandboxie_settings", { gameId, ...next, expectedEnabled });
            } catch (reason) {
              changed = reason === "sandboxie_settings_changed";
              throw reason;
            }
          },
          "games.sandboxie.saveError",
        );
        if (ok) {
          saved.current = next;
          setSettings(next);
          recordSave(change, true);
        } else {
          if (changed) {
            outdatedRef.current = true;
            setOutdated(true);
          } else {
            recordSave(change, false);
            setError("save");
          }
        }
        return ok;
      })
      .catch((reason: unknown) => {
        console.error("Failed to queue game Sandboxie settings:", reason);
        recordSave(change, false);
        setError("save");
        return false;
      });
    pending.current = operation;
    return operation;
  }

  function savePath(value: string) {
    const trimmed = value.trim();
    if (!trimmed) {
      setError("path");
      return;
    }
    setError(null);
    void saveChange({ virtualExecutablePath: trimmed }).then((ok) => {
      if (ok) setPath((current) => (current === value ? trimmed : current));
    });
  }

  function saveBox(value: string) {
    if (inherit) return;
    const trimmed = value.trim();
    if (!trimmed) {
      setError("box");
      return;
    }
    setError(null);
    void saveChange({ boxName: trimmed }).then((ok) => {
      if (ok) setBoxName((current) => (current === value ? trimmed : current));
    });
  }

  function changeInheritance(value: boolean) {
    setInherit(value);
    if (!value && !boxName.trim()) {
      setError("box");
      return;
    }
    setError(null);
    void saveChange({ boxName: value ? null : boxName.trim() }).then((ok) => {
      if (!ok) setInherit((current) => (current === value ? saved.current?.boxName === null : current));
    });
  }

  function changeEnabled(value: boolean) {
    if (!value) {
      setConfirm(true);
      return;
    }
    if (!path.trim()) {
      setError("path");
      return;
    }
    if (!inherit && !boxName.trim()) {
      setError("box");
      return;
    }
    setError(null);
    setEnabled(true);
    void saveChange({
      enabled: true,
      boxName: inherit ? null : boxName.trim(),
      virtualExecutablePath: path.trim(),
    }).then((ok) => {
      if (!ok) setEnabled(saved.current?.enabled ?? false);
    });
  }

  async function disableSandboxie() {
    if (await saveChange({ enabled: false })) {
      setEnabled(false);
      setConfirm(false);
    } else if (outdatedRef.current) setConfirm(false);
  }

  async function closeDialog() {
    if (closing.current || showing) return;
    if (!saved.current || outdatedRef.current) {
      onClose();
      return;
    }
    closing.current = true;
    try {
      await pending.current;
      if (outdatedRef.current) {
        onClose();
        return;
      }
      if (!path.trim()) {
        setError("path");
        return;
      }
      if (!inherit && !boxName.trim()) {
        setError("box");
        return;
      }
      setError(null);
      const ok = await saveChange({
        boxName: inherit ? null : boxName.trim(),
        virtualExecutablePath: path.trim(),
      });
      if (ok) onClose();
    } finally {
      closing.current = false;
    }
  }

  async function runFile() {
    if (busy || !sandboxie?.enabled || !settings?.enabled) return;
    setShowing(true);
    setRunError(null);
    try {
      const path = await invoke<string | null>("pick_game_file", {
        filterName: t("games.boxInstall.filter"),
        folder: false,
      });
      if (path !== null) await invoke("run_file_in_game_box", { gameId, path });
    } catch (reason) {
      console.error("Failed to run a file in a game's box:", reason);
      setRunError(boxInstallErrorKey(reason));
    } finally {
      setShowing(false);
    }
  }

  async function showGame() {
    if (busy || !sandboxie?.enabled || !settings?.enabled) return;
    setShowing(true);
    setError(null);
    try {
      await invoke("show_game_in_sandboxie", { gameId });
    } catch (reason) {
      console.error("Failed to show game in Sandboxie:", reason);
      setError("show");
    } finally {
      setShowing(false);
    }
  }

  return (
    <>
      {/* Opened once loaded, or the switch would visibly turn on. */}
      <Dialog.Root
        open={settings !== null || loadError}
        onOpenChange={(open) => {
          if (!open) void closeDialog();
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{t("games.sandboxie.title")}</Dialog.Title>
            {loadError && (
              <p role="alert" className="text-sm text-destructive">
                {t("games.sandboxie.loadError")}
              </p>
            )}
            {globalError && (
              <p role="alert" className="text-sm text-destructive">
                {t("games.sandboxie.globalLoadError")}
              </p>
            )}
            {sandboxie && !sandboxie.enabled && (
              <p className="text-sm text-muted-foreground">{t("games.sandboxie.globalDisabled")}</p>
            )}
            <div className="flex items-center justify-between gap-4">
              <label htmlFor={enabledId}>{t("games.sandboxie.enabled")}</label>
              <Switch.Root
                id={enabledId}
                checked={enabled}
                disabled={!settings || showing || confirm || outdated}
                onCheckedChange={changeEnabled}
                className="inline-flex h-5 w-9 items-center rounded-full bg-input p-0.5 data-checked:bg-primary disabled:opacity-50"
              >
                <Switch.Thumb className="size-4 rounded-full bg-white transition-transform data-checked:translate-x-4" />
              </Switch.Root>
            </div>
            <label htmlFor={inheritId} className="flex items-center gap-2 text-sm">
              <input
                id={inheritId}
                type="checkbox"
                checked={inherit}
                disabled={!settings || showing || outdated}
                onChange={(event) => changeInheritance(event.currentTarget.checked)}
              />
              {t("games.sandboxie.inherit")}
            </label>
            <div className="space-y-1">
              <label htmlFor={boxId} className="text-sm">
                {t("games.sandboxie.box")}
              </label>
              <div className="flex items-center gap-1">
                <select
                  id={boxId}
                  value={inherit ? defaultBox : chosenBox}
                  className="h-10 min-w-0 flex-1 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
                  disabled={!settings || showing || inherit || outdated}
                  aria-invalid={error === "box"}
                  aria-describedby={
                    settings && inherit ? boxDescriptionId : error === "box" && !outdated ? boxErrorId : undefined
                  }
                  onChange={(event) => {
                    setBoxName(event.currentTarget.value);
                    saveBox(event.currentTarget.value);
                  }}
                >
                  {inherit ? (
                    <option value={defaultBox}>{defaultBox}</option>
                  ) : (
                    <>
                      {boxName === "" && <option value="">{t("games.sandboxie.chooseBox")}</option>}
                      {boxName !== "" && !boxes?.includes(chosenBox) && (
                        <option value={boxName}>
                          {boxMissing ? t("games.sandboxie.missingBox", { box: boxName }) : boxName}
                        </option>
                      )}
                      {boxes?.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </>
                  )}
                </select>
                {renamable && (
                  <BoxRename
                    boxName={chosenBox}
                    boxId={null}
                    present
                    disabled={!settings || busy || confirm || outdated}
                    onRenamed={boxRenamed}
                  />
                )}
              </div>
              {boxMissing && (
                <p className="text-sm text-destructive">{t("games.sandboxie.boxMissing", { box: boxName })}</p>
              )}
              {settings && inherit && (
                <p id={boxDescriptionId} className="text-sm text-muted-foreground">
                  {t("games.sandboxie.boxInherited")}
                </p>
              )}
              {error === "box" && !outdated && (
                <p id={boxErrorId} role="alert" className="text-sm text-destructive">
                  {t("games.sandboxie.invalidBox")}
                </p>
              )}
            </div>
            <div className="space-y-1">
              <label htmlFor={pathId} className="text-sm">
                {t("games.sandboxie.path")}
              </label>
              <Input
                id={pathId}
                value={path}
                disabled={!settings || showing || outdated}
                aria-invalid={error === "path"}
                onChange={(event) => {
                  setPath(event.currentTarget.value);
                  setError(null);
                }}
                onBlur={(event) => savePath(event.currentTarget.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    event.currentTarget.blur();
                  }
                }}
              />
              <p className="whitespace-pre-line text-sm text-muted-foreground">
                {t("games.sandboxie.pathDescription")}
              </p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={!sandboxie?.enabled || !settings?.enabled || busy || outdated}
                onClick={() => setChoosing(true)}
              >
                {t("games.boxInstall.changeExecutable")}
              </Button>
            </div>
            {(outdated || (error && error !== "box")) && (
              <p role="alert" className="text-sm text-destructive">
                {t(
                  outdated
                    ? "games.sandboxie.changedError"
                    : `games.sandboxie.${error === "path" ? "invalidPath" : error === "save" ? "saveError" : "showError"}`,
                )}
              </p>
            )}
            {saveFailed && error !== "save" && !outdated && (
              <p role="alert" className="text-sm text-destructive">
                {t("games.sandboxie.saveError")}
              </p>
            )}
            {runError && (
              <p role="alert" className="text-sm text-destructive">
                {t(runError)}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                title={t("games.boxInstall.runFileHint")}
                disabled={!sandboxie?.enabled || !settings?.enabled || busy || outdated}
                onClick={() => void runFile()}
              >
                {t("games.boxInstall.runFile")}
              </Button>
              <Button
                type="button"
                variant="outline"
                title={t("games.boxReplace.hint")}
                disabled={!sandboxie?.enabled || !settings?.enabled || busy || outdated}
                onClick={() => setReplacing(true)}
              >
                {t("games.boxReplace.open")}
              </Button>
              <Button
                type="button"
                variant="outline"
                disabled={!sandboxie?.enabled || !settings?.enabled || busy || outdated}
                onClick={() => void showGame()}
              >
                {t("games.sandboxie.show")}
              </Button>
              {saveFailed && !outdated && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={busy}
                  onPointerDown={(event) => event.preventDefault()}
                  onClick={() => {
                    if (!closing.current && !busy) onClose();
                  }}
                >
                  {t("games.sandboxie.discardAndClose")}
                </Button>
              )}
              <Button type="button" variant="outline" disabled={showing} onClick={() => void closeDialog()}>
                {t("common.close")}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
      {replacing && <BoxFileReplacement gameId={gameId} onClose={() => setReplacing(false)} />}
      {choosing && settings && (
        <ChangeExecutableDialog
          gameId={gameId}
          current={settings.virtualExecutablePath}
          onClose={() => setChoosing(false)}
          onChanged={(virtualExecutablePath) => {
            const next = { ...(saved.current ?? settings), virtualExecutablePath };
            saved.current = next;
            setSettings(next);
            setPath(virtualExecutablePath);
            setError(null);
            setChoosing(false);
          }}
        />
      )}
      <AlertDialog.Root
        open={confirm}
        onOpenChange={(open) => {
          if (!open && !busy) setConfirm(false);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("games.sandboxie.confirmTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("games.sandboxie.confirmDescription")}
            </AlertDialog.Description>
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button type="button" variant="destructive" disabled={busy} onClick={() => void disableSandboxie()}>
                {t("games.sandboxie.confirm")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
