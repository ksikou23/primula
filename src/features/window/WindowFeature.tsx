import { Fragment, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { setUiSetting, useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { Button } from "@/components/ui/button";
import { useDelayedNotice } from "@/hooks/useDelayedNotice";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";
import { ErogamescapeLinkDialog } from "../games/ErogamescapeLinkDialog";
import { HiddenExecutablesDialog } from "./HiddenExecutablesDialog";
import { WindowListItem } from "./WindowListItem";
import { useHiddenExecutables } from "./useHiddenExecutables";
import { useWindowIcons } from "./useWindowIcons";
import { useWindowList, type WindowInfo } from "./useWindowList";
import { compareWindowOrder } from "./windowOrder";

type RegistrationMessage =
  | "registered"
  | "duplicateGame"
  | "pathAccessDenied"
  | "pathProcessUnavailable"
  | "pathUnknown"
  | "invalidGameTitle"
  | "invalidGamePath"
  | "registerGameError";

/** Offers to add a game from an open window; the windows are listed and refreshed only while the list is open. */
export function WindowFeature() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [closedByUser, setClosedByUser] = useState(false);

  if (open) {
    return (
      <WindowList
        onClose={() => {
          setOpen(false);
          setClosedByUser(true);
        }}
      />
    );
  }
  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.addFromWindowTitle")}</h2>
      <p className="text-sm text-muted-foreground">{t("home.addFromWindowDescription")}</p>
      {/* Returns focus here after the list is closed, but leaves it alone when the page first opens. */}
      <Button autoFocus={closedByUser} onClick={() => setOpen(true)}>
        {t("home.showWindowList")}
      </Button>
    </section>
  );
}

function WindowList({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const showHiddenExecutablesId = useId();
  const autoRefreshId = useId();
  const {
    hiddenExecutables,
    saving: hiddenSaving,
    getHiddenExecutableIndex,
    isExecutableHidden,
    hideExecutable,
    showExecutable,
    resetHiddenExecutables,
  } = useHiddenExecutables();
  const { values, saving } = useSettingsSnapshot();
  const autoRefresh = values.autoRefresh;
  const {
    windows,
    unregisteredWindows,
    checkingRegistration,
    registrationCheckFailed,
    automaticRegistrationError,
    error,
    automaticError,
    loadWindows,
  } = useWindowList(autoRefresh);
  const showError = useDelayedNotice(error !== null && automaticError);

  // Opening the list asks for the windows; with automatic refresh the list loads them itself.
  useEffect(() => {
    if (!autoRefresh) void loadWindows();
    // Only when the list opens, not when the refresh setting changes.
  }, []);
  const showRegistrationError = useDelayedNotice(automaticRegistrationError);
  const [showHiddenExecutables, setShowHiddenExecutables] = useState(false);
  const [registrationMessage, setRegistrationMessage] = useState<RegistrationMessage | null>(null);
  const [registering, setRegistering] = useState(false);
  const [linkGameId, setLinkGameId] = useState<string | null>(null);
  const [unverifiedWindow, setUnverifiedWindow] = useState<WindowInfo | null>(null);
  const registeringRef = useRef(false);
  const displayedWindows =
    unregisteredWindows
      ?.filter((windowInfo) => showHiddenExecutables || !windowInfo.exeName || !isExecutableHidden(windowInfo.exeName))
      .sort((a, b) => compareWindowOrder(a, b, getHiddenExecutableIndex)) ?? null;
  const firstHiddenWindowIndex = displayedWindows?.findIndex(
    (windowInfo) => windowInfo.exeName !== null && isExecutableHidden(windowInfo.exeName),
  );
  const getWindowIcon = useWindowIcons(windows, displayedWindows);

  async function registerGame(windowInfo: WindowInfo, allowUnverified = false) {
    if (registeringRef.current) {
      return;
    }
    if (!windowInfo.exePath) {
      setRegistrationMessage(
        windowInfo.exePathError === "access_denied"
          ? "pathAccessDenied"
          : windowInfo.exePathError === "process_unavailable"
            ? "pathProcessUnavailable"
            : "pathUnknown",
      );
      return;
    }
    registeringRef.current = true;
    setRegistering(true);
    setRegistrationMessage(null);
    try {
      const gameId = await trackErogamescapeOperation(() =>
        invoke<string>("register_game", {
          exePath: windowInfo.exePath,
          title: windowInfo.title,
          ...(windowInfo.processId === undefined ? {} : { processId: windowInfo.processId }),
          ...(allowUnverified ? { allowUnverified: true } : {}),
        }),
      );
      setRegistrationMessage("registered");
      gameRegistrationEvents.dispatchEvent(new Event("change"));
      if (values.erogamescapeOnRegistration) setLinkGameId(gameId);
    } catch (error) {
      if (error === "sandboxie_detection_error" && !allowUnverified) {
        setUnverifiedWindow(windowInfo);
      } else if (error === "duplicate") {
        setRegistrationMessage("duplicateGame");
        gameRegistrationEvents.dispatchEvent(new Event("change"));
      } else if (error === "invalid_title") {
        setRegistrationMessage("invalidGameTitle");
      } else if (error === "invalid_path") {
        setRegistrationMessage("invalidGamePath");
      } else {
        console.error("Failed to register game:", error);
        setRegistrationMessage("registerGameError");
      }
    } finally {
      registeringRef.current = false;
      setRegistering(false);
    }
  }

  async function changeAutoRefresh(enabled: boolean) {
    await setUiSetting("autoRefresh", enabled, "home.saveAutoRefreshError");
  }

  return (
    <section className="space-y-4">
      <AlertDialog.Root
        open={unverifiedWindow !== null}
        onOpenChange={(open) => {
          if (!open && !registeringRef.current) setUnverifiedWindow(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("home.sandboxieDetectionTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("home.sandboxieDetectionDescription")}
            </AlertDialog.Description>
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={registering} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="destructive"
                disabled={registering}
                onClick={() => {
                  if (!unverifiedWindow) return;
                  const selected = unverifiedWindow;
                  setUnverifiedWindow(null);
                  void registerGame(selected, true);
                }}
              >
                {t("home.sandboxieRegisterNormal")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
      {linkGameId && <ErogamescapeLinkDialog gameId={linkGameId} onClose={() => setLinkGameId(null)} />}
      <div className="flex items-center justify-between gap-4">
        <h2 className="text-lg font-semibold">{t("home.addFromWindowTitle")}</h2>
        <Button type="button" variant="outline" size="sm" autoFocus onClick={onClose}>
          {t("common.close")}
        </Button>
      </div>
      <div className="flex flex-col items-start gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Button onClick={() => void loadWindows()}>{t("home.loadWindows")}</Button>
          <div className="flex items-center gap-2">
            <Switch.Root
              id={autoRefreshId}
              checked={autoRefresh}
              disabled={Boolean(saving.autoRefresh)}
              onCheckedChange={(value) => void changeAutoRefresh(value)}
              className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary"
            >
              <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
            </Switch.Root>
            <label htmlFor={autoRefreshId} className="cursor-pointer text-sm font-medium">
              {t(autoRefresh ? "home.autoRefresh" : "home.manualRefresh")}
            </label>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <HiddenExecutablesDialog
            names={hiddenExecutables}
            saving={hiddenSaving}
            isHidden={isExecutableHidden}
            onAdd={hideExecutable}
            onShow={showExecutable}
            onReset={resetHiddenExecutables}
          />
          {hiddenExecutables.length > 0 && (
            <div className="flex items-center gap-2">
              <Switch.Root
                id={showHiddenExecutablesId}
                checked={!showHiddenExecutables}
                onCheckedChange={(isHiding) => setShowHiddenExecutables(!isHiding)}
                className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary"
              >
                <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
              </Switch.Root>
              <label htmlFor={showHiddenExecutablesId} className="cursor-pointer text-sm font-medium">
                {t(showHiddenExecutables ? "home.hideSettingOff" : "home.hideSettingOn")}
              </label>
            </div>
          )}
        </div>
      </div>
      {error !== null && (!automaticError || showError) && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      {windows !== null && registrationCheckFailed && (!automaticRegistrationError || showRegistrationError) && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.registeredWindowsCheckError")}
        </p>
      )}
      {checkingRegistration && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("home.checkingRegisteredWindows")}
        </p>
      )}
      {registrationMessage !== null && (
        <p
          role={registrationMessage === "registered" ? "status" : "alert"}
          className={cn("text-sm", registrationMessage === "registered" ? "text-foreground" : "text-destructive")}
        >
          {t(`home.${registrationMessage}`)}
        </p>
      )}
      {windows !== null &&
        unregisteredWindows !== null &&
        displayedWindows !== null &&
        (displayedWindows.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            {windows.length === 0
              ? t("home.noWindows")
              : unregisteredWindows.length === 0
                ? t("home.noUnregisteredWindows")
                : t("home.allWindowsHidden")}
          </p>
        ) : (
          <ul className="space-y-2">
            {displayedWindows.map((windowInfo, index) => {
              const isHidden = windowInfo.exeName !== null && isExecutableHidden(windowInfo.exeName);

              return (
                <Fragment key={`${windowInfo.title}-${index}`}>
                  {index > 0 && index === firstHiddenWindowIndex && (
                    <li role="separator" className="py-3">
                      <div className="border-t border-border" />
                    </li>
                  )}
                  <WindowListItem
                    title={windowInfo.title}
                    exeName={windowInfo.exeName}
                    exePath={windowInfo.exePath}
                    iconUrl={getWindowIcon(windowInfo.exePath)}
                    isHidden={isHidden}
                    registrationDisabled={registering || registrationCheckFailed}
                    hiddenSettingsDisabled={hiddenSaving}
                    onRegister={() => void registerGame(windowInfo)}
                    onToggleHidden={() => {
                      if (!windowInfo.exeName) {
                        return;
                      }
                      if (isHidden) {
                        void showExecutable(windowInfo.exeName);
                      } else {
                        void hideExecutable(windowInfo.exeName);
                      }
                    }}
                  />
                </Fragment>
              );
            })}
          </ul>
        ))}
    </section>
  );
}
