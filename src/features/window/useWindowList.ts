import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";

export type WindowInfo = {
  title: string;
  exeName: string | null;
  exePath: string | null;
  exePathError: "access_denied" | "process_unavailable" | "unknown" | null;
  lastActive: number | null;
  processId?: number;
};

type RegistrationCheck = {
  windows: WindowInfo[];
  revision: number;
  paths: Set<string> | null;
  automatic: boolean;
};

const autoRefreshInterval = 5000;
const failedRefreshInterval = 1000;

async function getRegisteredPaths(windows: WindowInfo[]) {
  const paths = windows.flatMap((windowInfo) => (windowInfo.exePath ? [windowInfo.exePath] : []));
  const registeredPaths = paths.length ? await invoke<string[]>("registered_window_paths", { paths }) : [];
  return new Set(registeredPaths);
}

export function useWindowList(autoRefresh: boolean) {
  const { t } = useTranslation();
  const [windows, setWindows] = useState<WindowInfo[] | null>(null);
  const [registrationRevision, setRegistrationRevision] = useState(0);
  const registrationRevisionRef = useRef(0);
  const [registrationCheck, setRegistrationCheck] = useState<RegistrationCheck | null>(null);
  const isLoadingRef = useRef(false);
  const manualRequestRef = useRef(false);
  const [error, setError] = useState<{ message: string; automatic: boolean } | null>(null);
  const currentCheck =
    registrationCheck?.windows === windows && registrationCheck.revision === registrationRevision
      ? registrationCheck
      : null;
  const registeredPaths = currentCheck?.paths;
  const registrationCheckFailed = currentCheck?.paths === null;
  const unregisteredWindows =
    windows !== null && currentCheck !== null
      ? registeredPaths
        ? windows.filter((windowInfo) => !windowInfo.exePath || !registeredPaths.has(windowInfo.exePath))
        : windows
      : null;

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
            automatic: false,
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
            automatic: false,
          });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [windows, registrationRevision, currentCheck]);

  const loadWindows = useCallback(
    async (automatic = false) => {
      if (isLoadingRef.current) {
        if (!automatic) manualRequestRef.current = true;
        return;
      }
      isLoadingRef.current = true;
      manualRequestRef.current = !automatic;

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
        const automaticResult = !manualRequestRef.current;
        setWindows(result);
        setRegistrationCheck((previous) => ({
          windows: result,
          revision,
          paths,
          automatic: automaticResult && (previous?.paths !== null || previous.automatic),
        }));
        setError(null);
      } catch (error) {
        setWindows(null);
        if (error === "unsupported_platform") {
          setError({ message: t("home.unsupportedPlatform"), automatic: false });
        } else {
          console.error("Failed to retrieve windows:", error);
          const automaticResult = !manualRequestRef.current;
          setError((previous) => ({
            message: t("home.loadError"),
            automatic: automaticResult && (previous === null || previous.automatic),
          }));
        }
      } finally {
        isLoadingRef.current = false;
      }
    },
    [t],
  );

  useEffect(() => {
    if (!autoRefresh) {
      return;
    }
    void loadWindows(true);
    const timer = window.setInterval(() => {
      void loadWindows(true);
    }, autoRefreshInterval);
    return () => window.clearInterval(timer);
  }, [autoRefresh, loadWindows]);

  useEffect(() => {
    if (!autoRefresh || !(error?.automatic || (registrationCheckFailed && currentCheck?.automatic))) {
      return;
    }
    const timer = window.setTimeout(() => void loadWindows(true), failedRefreshInterval);
    return () => window.clearTimeout(timer);
  }, [autoRefresh, error, registrationCheckFailed, currentCheck, loadWindows]);

  return {
    windows,
    unregisteredWindows,
    checkingRegistration: windows !== null && currentCheck === null,
    registrationCheckFailed,
    automaticRegistrationError: registrationCheckFailed && currentCheck?.automatic === true && autoRefresh,
    error: error?.message ?? null,
    automaticError: error?.automatic === true && autoRefresh,
    loadWindows,
  };
}
