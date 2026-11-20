import { Fragment, useCallback, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { Button } from "@/components/ui/button";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";
import { HiddenExecutablesDialog } from "./HiddenExecutablesDialog";
import { WindowListItem } from "./WindowListItem";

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
          <HiddenExecutablesDialog
            names={hiddenSettings.names}
            loadFailed={hiddenSettings.loadFailed}
            saveFailed={settingsError === "save"}
            isHidden={(exeName) => isExecutableHidden(exeName, hiddenSettings.names)}
            onAdd={hideExecutable}
            onShow={showExecutable}
            onReset={() => saveHiddenExecutables([...defaultHiddenExecutables])}
          />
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
                  <WindowListItem
                    title={windowInfo.title}
                    exeName={windowInfo.exeName}
                    exePath={windowInfo.exePath}
                    isHidden={isHidden}
                    registrationDisabled={registering || registrationCheckFailed}
                    hiddenSettingsLoadFailed={hiddenSettings.loadFailed}
                    onRegister={() => void registerGame(windowInfo)}
                    onToggleHidden={() => {
                      if (!windowInfo.exeName) {
                        return;
                      }
                      if (isHidden) {
                        showExecutable(windowInfo.exeName);
                      } else {
                        hideExecutable(windowInfo.exeName);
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
