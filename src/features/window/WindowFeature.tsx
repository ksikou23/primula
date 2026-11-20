import { Fragment, useCallback, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Switch } from "@base-ui/react/switch";
import { Eye, EyeOff, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";

type WindowInfo = {
  title: string;
  exeName: string | null;
  exePath: string | null;
  exePathError: "access_denied" | "process_unavailable" | "unknown" | null;
};

type RegistrationCheck = {
  windows: WindowInfo[];
  revision: number;
  paths: Set<string> | null;
};

type RegistrationMessage =
  | "registered"
  | "duplicateGame"
  | "pathAccessDenied"
  | "pathProcessUnavailable"
  | "pathUnknown"
  | "invalidGameTitle"
  | "invalidGamePath"
  | "registerGameError";

type HiddenExecutableSettings = {
  names: string[];
  loadFailed: boolean;
};

type SettingsError = "load" | "save" | null;
type NewExecutableError = "empty" | "invalid" | "duplicate" | null;

const hiddenExecutableStorageKey = "primula-hidden-executables";
const autoRefreshStorageKey = "primula-window-auto-refresh";
const autoRefreshInterval = 5000;
const defaultHiddenExecutables = [
  "primula.exe",
  "explorer.exe",
  "taskmgr.exe",
  "systemsettings.exe",
  "windowsterminal.exe",
  "notepad.exe",
  "msedge.exe",
  "chrome.exe",
  "brave.exe",
  "firefox.exe",
  "winword.exe",
  "excel.exe",
  "powerpnt.exe",
  "outlook.exe",
  "onenote.exe",
  "msaccess.exe",
  "mspub.exe",
];

function normalizeExecutableName(exeName: string) {
  return exeName.trim().toLowerCase();
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function readHiddenExecutableSettings(): HiddenExecutableSettings {
  try {
    const storedSettings = window.localStorage.getItem(
      hiddenExecutableStorageKey
    );
    if (storedSettings === null) {
      return { names: [...defaultHiddenExecutables], loadFailed: false };
    }

    const parsedSettings: unknown = JSON.parse(storedSettings);
    if (!isStringArray(parsedSettings)) {
      throw new Error("Stored hidden executable settings are invalid.");
    }

    const uniqueNames = new Map<string, string>();
    for (const exeName of parsedSettings) {
      const trimmedName = exeName.trim();
      const normalizedName = normalizeExecutableName(trimmedName);
      if (normalizedName && !uniqueNames.has(normalizedName)) {
        uniqueNames.set(normalizedName, trimmedName);
      }
    }

    return { names: [...uniqueNames.values()], loadFailed: false };
  } catch (error) {
    console.error("Failed to load hidden executable settings:", error);
    return { names: [], loadFailed: true };
  }
}

function getHiddenExecutableIndex(exeName: string, hiddenNames: string[]) {
  const normalizedName = normalizeExecutableName(exeName);
  return hiddenNames.findIndex(
    (hiddenName) => normalizeExecutableName(hiddenName) === normalizedName
  );
}

function isExecutableHidden(exeName: string, hiddenNames: string[]) {
  return getHiddenExecutableIndex(exeName, hiddenNames) !== -1;
}

function readAutoRefreshSettings() {
  try {
    const stored = window.localStorage.getItem(autoRefreshStorageKey);
    if (stored === null) {
      return { enabled: true, loadFailed: false };
    }
    if (stored !== "true" && stored !== "false") {
      throw new Error("Stored automatic refresh setting is invalid.");
    }
    return { enabled: stored === "true", loadFailed: false };
  } catch (error) {
    console.error("Failed to load automatic refresh setting:", error);
    return { enabled: true, loadFailed: true };
  }
}

async function getRegisteredPaths(windows: WindowInfo[]) {
  const paths = windows.flatMap((windowInfo) =>
    windowInfo.exePath ? [windowInfo.exePath] : []
  );
  const registeredPaths = paths.length
    ? await invoke<string[]>("registered_window_paths", { paths })
    : [];
  return new Set(registeredPaths);
}

export function WindowFeature() {
  const { t } = useTranslation();
  const showHiddenExecutablesId = useId();
  const autoRefreshId = useId();
  const newExecutableErrorId = useId();
  const [hiddenSettings, setHiddenSettings] = useState(
    readHiddenExecutableSettings
  );
  const [settingsError, setSettingsError] = useState<SettingsError>(
    hiddenSettings.loadFailed ? "load" : null
  );
  const [windows, setWindows] = useState<WindowInfo[] | null>(null);
  const [registrationRevision, setRegistrationRevision] = useState(0);
  const registrationRevisionRef = useRef(0);
  const [registrationCheck, setRegistrationCheck] =
    useState<RegistrationCheck | null>(null);
  const isLoadingRef = useRef(false);
  const [autoRefresh, setAutoRefresh] = useState(readAutoRefreshSettings);
  const [autoRefreshError, setAutoRefreshError] = useState<SettingsError>(
    autoRefresh.loadFailed ? "load" : null
  );
  const [showHiddenExecutables, setShowHiddenExecutables] = useState(false);
  const [newExecutable, setNewExecutable] = useState("");
  const [newExecutableError, setNewExecutableError] =
    useState<NewExecutableError>(null);
  const [resetDialogOpen, setResetDialogOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [registrationMessage, setRegistrationMessage] =
    useState<RegistrationMessage | null>(null);
  const [registering, setRegistering] = useState(false);
  const registeringRef = useRef(false);
  const currentCheck =
    registrationCheck?.windows === windows &&
    registrationCheck.revision === registrationRevision
      ? registrationCheck
      : null;
  const registeredPaths = currentCheck?.paths;
  const registrationCheckFailed = currentCheck?.paths === null;
  const unregisteredWindows =
    windows !== null && currentCheck !== null
      ? registeredPaths
        ? windows.filter(
            (windowInfo) =>
              !windowInfo.exePath || !registeredPaths.has(windowInfo.exePath)
          )
        : windows
      : null;
  const displayedWindows =
    unregisteredWindows
      ?.filter(
        (windowInfo) =>
          showHiddenExecutables ||
          !windowInfo.exeName ||
          !isExecutableHidden(windowInfo.exeName, hiddenSettings.names)
      )
      .sort((a, b) => {
        const indexA = a.exeName
          ? getHiddenExecutableIndex(a.exeName, hiddenSettings.names)
          : -1;
        const indexB = b.exeName
          ? getHiddenExecutableIndex(b.exeName, hiddenSettings.names)
          : -1;
        return indexA - indexB;
      }) ?? null;
  const firstHiddenWindowIndex = displayedWindows?.findIndex(
    (windowInfo) =>
      windowInfo.exeName !== null &&
      isExecutableHidden(windowInfo.exeName, hiddenSettings.names)
  );

  useEffect(() => {
    function invalidateRegistrationCheck() {
      registrationRevisionRef.current += 1;
      setRegistrationRevision(registrationRevisionRef.current);
    }

    gameRegistrationEvents.addEventListener("change", invalidateRegistrationCheck);
    return () => {
      gameRegistrationEvents.removeEventListener("change", invalidateRegistrationCheck);
    };
  }, []);

  useEffect(() => {
    if (windows === null || currentCheck !== null) {
      return;
    }
    let cancelled = false;
    getRegisteredPaths(windows)
      .then((registeredPaths) => {
        if (!cancelled) {
          setRegistrationCheck({
            windows,
            revision: registrationRevision,
            paths: registeredPaths,
          });
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          console.error("Failed to check registered window paths:", error);
          setRegistrationCheck({
            windows,
            revision: registrationRevision,
            paths: null,
          });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [windows, registrationRevision, currentCheck]);

  function saveHiddenExecutables(names: string[]) {
    try {
      window.localStorage.setItem(
        hiddenExecutableStorageKey,
        JSON.stringify(names)
      );
    } catch (error) {
      console.error("Failed to save hidden executable settings:", error);
      setSettingsError("save");
      return false;
    }

    setHiddenSettings({ names, loadFailed: false });
    setSettingsError(null);
    return true;
  }

  function hideExecutable(exeName: string) {
    if (hiddenSettings.loadFailed) {
      setSettingsError("load");
      return false;
    }
    if (isExecutableHidden(exeName, hiddenSettings.names)) {
      return false;
    }

    return saveHiddenExecutables([
      ...hiddenSettings.names,
      exeName.trim(),
    ]);
  }

  function addHiddenExecutable() {
    const exeName = newExecutable.trim();
    if (!exeName) {
      setNewExecutableError("empty");
      return;
    }
    if (/[\\/:*?"<>|\x00-\x1f]/.test(exeName)) {
      setNewExecutableError("invalid");
      return;
    }
    if (isExecutableHidden(exeName, hiddenSettings.names)) {
      setNewExecutableError("duplicate");
      return;
    }
    if (hideExecutable(exeName)) {
      setNewExecutable("");
      setNewExecutableError(null);
    }
  }

  function showExecutable(exeName: string) {
    saveHiddenExecutables(
      hiddenSettings.names.filter(
        (hiddenName) =>
          normalizeExecutableName(hiddenName) !==
          normalizeExecutableName(exeName)
      )
    );
  }

  const loadWindows = useCallback(async () => {
    if (isLoadingRef.current) {
      return;
    }
    isLoadingRef.current = true;

    try {
      const result = await invoke<WindowInfo[]>("list_windows");
      const revision = registrationRevisionRef.current;
      let paths: Set<string> | null;
      try {
        paths = await getRegisteredPaths(result);
      } catch (error) {
        console.error("Failed to check registered window paths:", error);
        paths = null;
      }
      setWindows(result);
      setRegistrationCheck({ windows: result, revision, paths });
      setError(null);
    } catch (error) {
      setWindows(null);
      if (error === "unsupported_platform") {
        setError(t("home.unsupportedPlatform"));
      } else {
        console.error("Failed to retrieve windows:", error);
        setError(t("home.loadError"));
      }
    } finally {
      isLoadingRef.current = false;
    }
  }, [t]);

  async function registerGame(windowInfo: WindowInfo) {
    if (registeringRef.current) {
      return;
    }
    if (!windowInfo.exePath) {
      setRegistrationMessage(
        windowInfo.exePathError === "access_denied"
          ? "pathAccessDenied"
          : windowInfo.exePathError === "process_unavailable"
            ? "pathProcessUnavailable"
            : "pathUnknown"
      );
      return;
    }
    registeringRef.current = true;
    setRegistering(true);
    setRegistrationMessage(null);
    try {
      await invoke("register_game", {
        exePath: windowInfo.exePath,
        title: windowInfo.title,
      });
      setRegistrationMessage("registered");
      gameRegistrationEvents.dispatchEvent(new Event("change"));
    } catch (error) {
      if (error === "duplicate") {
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

  useEffect(() => {
    if (!autoRefresh.enabled) {
      return;
    }
    void loadWindows();
    const timer = window.setInterval(() => {
      void loadWindows();
    }, autoRefreshInterval);
    return () => window.clearInterval(timer);
  }, [autoRefresh.enabled, loadWindows]);

  function changeAutoRefresh(enabled: boolean) {
    try {
      window.localStorage.setItem(autoRefreshStorageKey, String(enabled));
    } catch (error) {
      console.error("Failed to save automatic refresh setting:", error);
      setAutoRefreshError("save");
      return;
    }
    setAutoRefresh({ enabled, loadFailed: false });
    setAutoRefreshError(null);
  }

  return (
    <section className="space-y-4">
      <h2 className="text-lg font-semibold">{t("home.windowListTitle")}</h2>
      <div className="flex flex-col items-start gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Button onClick={() => void loadWindows()}>
            {t("home.loadWindows")}
          </Button>
          <div className="flex items-center gap-2">
            <Switch.Root
              id={autoRefreshId}
              checked={autoRefresh.enabled}
              onCheckedChange={changeAutoRefresh}
              className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary"
            >
              <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
            </Switch.Root>
            <label htmlFor={autoRefreshId} className="cursor-pointer text-sm font-medium">
              {t(autoRefresh.enabled ? "home.autoRefresh" : "home.manualRefresh")}
            </label>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Dialog.Root>
            <Dialog.Trigger
              render={<Button type="button" variant="outline" />}
            >
              {t("home.hiddenExecutables")}
            </Dialog.Trigger>
            <Dialog.Portal>
              <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
              <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
                <Dialog.Title className="text-lg font-semibold">
                  {t("home.hiddenExecutables")}
                </Dialog.Title>
                <Dialog.Description className="text-sm text-muted-foreground">
                  {t("home.hiddenExecutablesCaseInsensitive")}
                </Dialog.Description>
                {hiddenSettings.loadFailed && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("home.loadHiddenExecutablesError")}
                  </p>
                )}
                {settingsError === "save" && (
                  <p role="alert" className="text-sm text-destructive">
                    {t("home.saveHiddenExecutablesError")}
                  </p>
                )}
                {hiddenSettings.names.length > 0 ? (
                  <ul className="min-h-0 space-y-2 overflow-y-auto">
                    {hiddenSettings.names.map((exeName, index) => (
                      <li
                        key={`${normalizeExecutableName(exeName)}-${index}`}
                        className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-4 text-card-foreground"
                      >
                        <p className="break-all text-sm">{exeName}</p>
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => showExecutable(exeName)}
                          aria-label={t("home.showExecutable", { exeName })}
                          className="shrink-0"
                        >
                          <Eye aria-hidden="true" />
                          {t("home.show")}
                        </Button>
                      </li>
                    ))}
                  </ul>
                ) : !hiddenSettings.loadFailed ? (
                  <p className="text-sm text-muted-foreground">
                    {t("home.noHiddenExecutables")}
                  </p>
                ) : null}
                <form
                  className="space-y-2"
                  onSubmit={(event) => {
                    event.preventDefault();
                    addHiddenExecutable();
                  }}
                >
                  <div className="flex items-center gap-2">
                    <Input
                      aria-label={t("home.executableName")}
                      value={newExecutable}
                      onChange={(event) => {
                        setNewExecutable(event.currentTarget.value);
                        setNewExecutableError(null);
                      }}
                      placeholder={t("home.executableNamePlaceholder")}
                      disabled={hiddenSettings.loadFailed}
                      aria-invalid={newExecutableError !== null}
                      aria-describedby={
                        newExecutableError ? newExecutableErrorId : undefined
                      }
                    />
                    <Button type="submit" disabled={hiddenSettings.loadFailed}>
                      {t("home.addExecutable")}
                    </Button>
                  </div>
                  {newExecutableError !== null && (
                    <p
                      id={newExecutableErrorId}
                      role="alert"
                      className="text-sm text-destructive"
                    >
                      {t(
                        newExecutableError === "empty"
                          ? "home.emptyExecutableName"
                          : newExecutableError === "invalid"
                            ? "home.invalidExecutableName"
                            : "home.duplicateExecutableName"
                      )}
                    </p>
                  )}
                </form>
                <div className="flex flex-wrap justify-end gap-2">
                  <AlertDialog.Root
                    open={resetDialogOpen}
                    onOpenChange={setResetDialogOpen}
                  >
                    <AlertDialog.Trigger
                      render={<Button type="button" variant="outline" />}
                    >
                      {t("home.resetHiddenExecutables")}
                    </AlertDialog.Trigger>
                    <AlertDialog.Portal>
                      <AlertDialog.Backdrop className="fixed inset-0 z-[60] bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
                      <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-[60] flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
                        <AlertDialog.Title className="text-lg font-semibold">
                          {t("home.resetHiddenExecutables")}
                        </AlertDialog.Title>
                        <AlertDialog.Description className="text-sm text-muted-foreground">
                          {t("home.resetHiddenExecutablesConfirmation")}
                        </AlertDialog.Description>
                        <div className="flex flex-wrap justify-end gap-2">
                          <AlertDialog.Close
                            render={<Button type="button" variant="outline" />}
                          >
                            {t("common.cancel")}
                          </AlertDialog.Close>
                          <Button
                            type="button"
                            variant="destructive"
                            onClick={() => {
                              saveHiddenExecutables([...defaultHiddenExecutables]);
                              setResetDialogOpen(false);
                            }}
                          >
                            {t("home.resetHiddenExecutables")}
                          </Button>
                        </div>
                      </AlertDialog.Popup>
                    </AlertDialog.Portal>
                  </AlertDialog.Root>
                  <Dialog.Close
                    render={<Button type="button" variant="outline" />}
                  >
                    {t("common.close")}
                  </Dialog.Close>
                </div>
              </Dialog.Popup>
            </Dialog.Portal>
          </Dialog.Root>
          {hiddenSettings.names.length > 0 && (
            <div className="flex items-center gap-2">
              <Switch.Root
                id={showHiddenExecutablesId}
                checked={!showHiddenExecutables}
                onCheckedChange={(isHiding) =>
                  setShowHiddenExecutables(!isHiding)
                }
                className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary"
              >
                <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
              </Switch.Root>
              <label
                htmlFor={showHiddenExecutablesId}
                className="cursor-pointer text-sm font-medium"
              >
                {t(
                  showHiddenExecutables
                    ? "home.hideSettingOff"
                    : "home.hideSettingOn"
                )}
              </label>
            </div>
          )}
        </div>
      </div>
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      {windows !== null && registrationCheckFailed && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.registeredWindowsCheckError")}
        </p>
      )}
      {windows !== null && currentCheck === null && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("home.checkingRegisteredWindows")}
        </p>
      )}
      {registrationMessage !== null && (
        <p
          role={registrationMessage === "registered" ? "status" : "alert"}
          className={cn(
            "text-sm",
            registrationMessage === "registered" ? "text-foreground" : "text-destructive"
          )}
        >
          {t(`home.${registrationMessage}`)}
        </p>
      )}
      {autoRefreshError !== null && (
        <p role="alert" className="text-sm text-destructive">
          {t(
            autoRefreshError === "load"
              ? "home.loadAutoRefreshError"
              : "home.saveAutoRefreshError"
          )}
        </p>
      )}
      {settingsError === "load" && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.loadHiddenExecutablesError")}
        </p>
      )}
      {settingsError === "save" && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.saveHiddenExecutablesError")}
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
              const isHidden =
                windowInfo.exeName !== null &&
                isExecutableHidden(
                  windowInfo.exeName,
                  hiddenSettings.names
                );

              return (
                <Fragment key={`${windowInfo.title}-${index}`}>
                  {index > 0 && index === firstHiddenWindowIndex && (
                    <li role="separator" className="py-3">
                      <div className="border-t border-border" />
                    </li>
                  )}
                  <li
                    className={cn(
                      "flex items-start justify-between gap-4 rounded-lg border border-border p-4 text-card-foreground",
                      isHidden ? "bg-muted/50" : "bg-card"
                    )}
                  >
                    <div className="min-w-0 flex-1">
                      <p
                        title={windowInfo.title}
                        className={cn(
                          "truncate text-lg font-semibold",
                          isHidden && "text-muted-foreground"
                        )}
                      >
                        {windowInfo.title}
                      </p>
                      <p
                        title={windowInfo.exePath ?? undefined}
                        className="break-all text-sm text-muted-foreground"
                      >
                        {windowInfo.exeName ?? t("home.exeNameUnavailable")}
                      </p>
                    </div>
                    <div className="flex shrink-0 flex-col items-end gap-1">
                      <Button
                        size="sm"
                        disabled={registering || registrationCheckFailed}
                        onClick={() => void registerGame(windowInfo)}
                        aria-label={t("home.registerWindow", {
                          title: windowInfo.title,
                        })}
                      >
                        <Plus aria-hidden="true" />
                        {t("home.registerGame")}
                      </Button>
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={
                          hiddenSettings.loadFailed || !windowInfo.exeName?.trim()
                        }
                        onClick={() => {
                          if (!windowInfo.exeName) {
                            return;
                          }
                          if (isHidden) {
                            showExecutable(windowInfo.exeName);
                          } else {
                            hideExecutable(windowInfo.exeName);
                          }
                        }}
                        aria-label={t(
                          isHidden ? "home.showExecutable" : "home.hideExecutable",
                          {
                            exeName:
                              windowInfo.exeName ??
                              t("home.exeNameUnavailable"),
                          }
                        )}
                        className="shrink-0"
                      >
                        {isHidden ? (
                          <Eye aria-hidden="true" />
                        ) : (
                          <EyeOff aria-hidden="true" />
                        )}
                        {t(isHidden ? "home.show" : "home.hide")}
                      </Button>
                      {isHidden && (
                        <p className="max-w-40 break-words text-right text-xs text-muted-foreground">
                          {t("home.hiddenStatus")}
                        </p>
                      )}
                    </div>
                  </li>
                </Fragment>
              );
            })}
          </ul>
        ))}
    </section>
  );
}
