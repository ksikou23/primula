import { useEffect, useRef, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { TabsContent } from "@/components/ui/tabs";
import { useRunningGamesSnapshot } from "@/features/games/runningGames";
import { RemoteAudioSettings } from "./RemoteAudioSettings";
import { RemoteAuditLog } from "./RemoteAuditLog";
import { SectionTabs } from "./RemoteSections";
import { RemoteSetup, type RemoteSettingsValue } from "./RemoteSetup";
import { RunningRemote } from "./RunningRemote";
import { remoteErrorKey } from "./remoteError";

/** The choices for ending a stream that no device uses; 0 never ends it. */
const IDLE_STOP_CHOICES = [0, 15, 30, 60, 120, 180];

type Session = {
  port: number;
  gameId: string | null;
  origin: string;
  streamError: string | null;
  focusFailed: boolean;
  /** The remote streams other PCs' games but not this PC's: it is set to, or GStreamer is missing. */
  hubOnly: boolean;
};

/** This PC's remote: what to do to start it, or while it runs, its devices, other PCs and settings. */
export function RemoteSettings() {
  const { t } = useTranslation();
  const runningGames = useRunningGamesSnapshot();
  const games = runningGames.status === "loaded" ? runningGames.result.games : [];
  const [remoteSettings, setRemoteSettings] = useState<RemoteSettingsValue | null>(null);
  const [settingsLoadError, setSettingsLoadError] = useState("");
  const [savedPort, setSavedPort] = useState<number | undefined>();
  const [portLoadError, setPortLoadError] = useState("");
  const [session, setSession] = useState<Session | null>(null);
  const [busy, setBusy] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const errorKey = remoteErrorKey(error);
  const hubOnly = remoteSettings?.hubOnly ?? false;
  const running = loaded ? session : null;
  const refreshing = useRef<Promise<void> | null>(null);
  const operating = useRef(false);
  const unsupported = useRef(false);
  const mounted = useRef(false);
  /** The shown error is about the status, and no longer applies once the remote runs again. */
  const statusFailed = useRef(false);

  async function loadPort() {
    try {
      const current = await invoke<number>("get_remote_port");
      if (mounted.current) {
        setSavedPort(current);
        setPortLoadError("");
      }
    } catch (reason) {
      console.error("Failed to load remote port:", reason);
      if (mounted.current) setPortLoadError(String(reason));
    }
  }

  async function loadRemoteSettings() {
    try {
      const current = await invoke<RemoteSettingsValue>("get_remote_settings");
      if (mounted.current) {
        setRemoteSettings(current);
        setSettingsLoadError("");
      }
    } catch (reason) {
      console.error("Failed to load remote settings:", reason);
      if (mounted.current) setSettingsLoadError(String(reason));
    }
  }

  function refresh(): Promise<void> {
    if (refreshing.current) return refreshing.current;
    const request = (async () => {
      try {
        const current = await invoke<Session | null>("get_remote_status");
        if (!mounted.current) return;
        setSession(current);
        setLoaded(true);
        if (current && statusFailed.current) {
          statusFailed.current = false;
          setError("");
        }
      } catch (reason) {
        console.error("Failed to refresh remote status:", reason);
        if (mounted.current) {
          unsupported.current = reason === "unsupported_platform";
          setLoaded(false);
          statusFailed.current = true;
          setError(reason === "unsupported_platform" ? t("remoteAdmin.unsupported") : String(reason));
        }
      }
    })();
    refreshing.current = request;
    void request.finally(() => {
      if (refreshing.current === request) refreshing.current = null;
    });
    return request;
  }

  useEffect(() => {
    mounted.current = true;
    void refresh();
    void loadPort();
    void loadRemoteSettings();
    const timer = window.setInterval(() => {
      if (!operating.current && !unsupported.current) void refresh();
    }, 1000);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only on mount
  }, []);

  async function run(action: () => Promise<void>) {
    if (operating.current) return;
    operating.current = true;
    setBusy(true);
    setError("");
    try {
      await refreshing.current;
      await action();
      await refresh();
    } catch (reason) {
      console.error("Remote operation failed:", reason);
      statusFailed.current = false;
      setError(String(reason));
    } finally {
      operating.current = false;
      setBusy(false);
    }
  }

  function updateSettings(saved: Partial<RemoteSettingsValue>) {
    setRemoteSettings((current) => current && { ...current, ...saved });
  }

  // These can be changed whether or not the remote is running.
  const commonSettings = (
    <>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor="remote-notify-connections" className="text-base font-semibold">
            {t("remoteAdmin.notifyConnections")}
          </label>
          <p className="text-muted-foreground">{t("remoteAdmin.notifyConnectionsDescription")}</p>
        </div>
        <Switch.Root
          id="remote-notify-connections"
          checked={remoteSettings?.notifyConnections ?? false}
          disabled={busy || !remoteSettings}
          onCheckedChange={(enabled) =>
            void run(async () => {
              await invoke("set_remote_connection_notifications", { enabled });
              updateSettings({ notifyConnections: enabled });
            })
          }
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {!hubOnly && (
        <div className="flex items-center justify-between gap-4">
          <div className="space-y-1">
            <label htmlFor="remote-idle-stop" className="text-base font-semibold">
              {t("remoteAdmin.idleStop")}
            </label>
            <p id="remote-idle-stop-description" className="text-muted-foreground">
              {t("remoteAdmin.idleStopDescription")}
            </p>
          </div>
          <select
            id="remote-idle-stop"
            aria-describedby="remote-idle-stop-description"
            value={remoteSettings?.idleStopMinutes ?? 0}
            disabled={busy || !remoteSettings}
            onChange={(event) => {
              const minutes = Number(event.currentTarget.value);
              void run(async () => {
                await invoke("set_remote_idle_stop_minutes", { minutes });
                updateSettings({ idleStopMinutes: minutes });
              });
            }}
            className="h-10 shrink-0 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
          >
            {IDLE_STOP_CHOICES.map((minutes) => (
              <option key={minutes} value={minutes}>
                {minutes === 0 ? t("remoteAdmin.idleStopNever") : t("remoteAdmin.idleStopMinutes", { minutes })}
              </option>
            ))}
          </select>
        </div>
      )}
      {!hubOnly && <RemoteAudioSettings />}
    </>
  );

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 space-y-1 text-sm">
          <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="flex items-center gap-2 font-medium">
              <span
                aria-hidden="true"
                className={`size-2 rounded-full ${running ? "bg-primary" : !loaded && error ? "bg-destructive" : "bg-muted-foreground"}`}
              />
              {t(
                !loaded
                  ? "remoteAdmin.statusUnknown"
                  : running
                    ? "remoteAdmin.statusRunning"
                    : "remoteAdmin.statusStopped",
              )}
            </span>
            {running && <span className="break-all">{running.origin}</span>}
          </p>
          {running && (
            <p className="text-muted-foreground">
              {running.gameId
                ? `${t("remoteAdmin.activeGame")}: ${games.find((game) => game.gameId === running.gameId)?.title || running.gameId}`
                : t(hubOnly ? "remoteAdmin.modes.hub" : "remoteAdmin.pairingOnlyActive")}
            </p>
          )}
        </div>
        {(session || remoteSettings?.enabled) && (
          <Button
            type="button"
            variant="outline"
            disabled={busy || (!loaded && !session)}
            onClick={() =>
              void run(async () => {
                await invoke("stop_remote");
                updateSettings({ enabled: false });
              })
            }
          >
            {t("remoteAdmin.stop")}
          </Button>
        )}
      </div>
      {running?.hubOnly && remoteSettings && !hubOnly && (
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.hubOnly")}</p>
      )}
      {running?.gameId && runningGames.status === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.gamesError")}
        </p>
      )}
      {running?.streamError && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("remoteAdmin.streamError")}: {running.streamError}
        </p>
      )}
      {running?.focusFailed && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.focusFailed")}
        </p>
      )}
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("remoteAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
      {settingsLoadError && (
        <div role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.settingsLoadError")}: {settingsLoadError}{" "}
          <Button type="button" variant="outline" onClick={() => void loadRemoteSettings()}>
            {t("remoteAdmin.retryPort")}
          </Button>
        </div>
      )}
      {portLoadError && (
        <div role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.portLoadError")}: {portLoadError}{" "}
          <Button type="button" variant="outline" onClick={() => void loadPort()}>
            {t("remoteAdmin.retryPort")}
          </Button>
        </div>
      )}
      {running && (
        <RunningRemote origin={running.origin} port={running.port} hubOnly={hubOnly}>
          {commonSettings}
        </RunningRemote>
      )}
      {/* Not before the status is known, or the steps would flash while the remote is running. */}
      {!session && (loaded || error) && (
        <SectionTabs
          tabs={[
            { value: "setup", title: t("remoteAdmin.tabs.setup") },
            { value: "settings", title: t("remoteAdmin.tabs.settings") },
            { value: "log", title: t("remoteAdmin.auditLog.title") },
          ]}
        >
          {/* Kept, so that what was entered is still there after looking at another tab. */}
          <TabsContent value="setup" className="p-2" keepMounted>
            <RemoteSetup
              settings={remoteSettings}
              savedPort={savedPort}
              disabled={busy || !loaded}
              run={run}
              onSettingsSaved={updateSettings}
              onPortSaved={setSavedPort}
            />
          </TabsContent>
          {/* Kept, so that its settings are already loaded when it is opened. */}
          <TabsContent value="settings" className="space-y-8 p-2" keepMounted>
            {commonSettings}
          </TabsContent>
          <TabsContent value="log" className="p-2">
            <RemoteAuditLog relay={false} />
          </TabsContent>
        </SectionTabs>
      )}
    </div>
  );
}
