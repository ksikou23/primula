import { useEffect, useRef, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useRunningGamesSnapshot } from "@/features/games/runningGames";
import { remoteErrorKey } from "./remoteError";

type Session = {
  port: number;
  gameId: string | null;
  origin: string;
  streamError: string | null;
  focusFailed: boolean;
  /** Without GStreamer, the remote streams other PCs' games but not this PC's. */
  hubOnly: boolean;
};
/** A hub is another PC's Primula that shows this PC's games among its own. */
type DeviceKind = "device" | "hub";
type Device = {
  id: string;
  name: string;
  kind: DeviceKind;
  unlock: "none" | "passkey";
  background_lock_seconds: number;
};

/** Another PC whose games this PC shows among its own, and whether it answered when checked. */
type Peer = { id: string; name: string; origin: string; status: string };
const PEER_STATUSES = [
  "ok",
  "peer_unreachable",
  "peer_rejected",
  "peer_protocol_mismatch",
  "peer_unavailable",
  "peer_invalid_response",
] as const;

/** The times the remote accepts for locking a device that returns from the background. */
const BACKGROUND_LOCK_CHOICES = [0, 60, 120, 300, 600];
// Times are Unix seconds.
type Passkey = { id: string; name: string; created_at: number; last_used_at: number | null };
type Pin = { pin: string; expires_in_seconds: number };
type RemoteSettingsValue = { enabled: boolean; origin: string; notifyConnections: boolean };

const requiredSoftware = [
  { name: "Tailscale", url: "https://tailscale.com/download", description: "remoteAdmin.tailscaleRequirement" },
  {
    name: "GStreamer",
    url: "https://gstreamer.freedesktop.org/download/",
    description: "remoteAdmin.gstreamerRequirement",
  },
] as const;

function serveHttpsPort(origin: string): number | null {
  if (!origin) return 443;
  try {
    const url = new URL(origin);
    if (
      url.protocol !== "https:" ||
      !url.hostname.endsWith(".ts.net") ||
      url.hostname === ".ts.net" ||
      url.username ||
      url.password ||
      url.pathname !== "/" ||
      url.search ||
      url.hash ||
      url.port === "0"
    )
      return null;
    return url.port ? Number(url.port) : 443;
  } catch {
    return null;
  }
}

export function RemoteSettings() {
  const { t, i18n } = useTranslation();
  const backgroundLockLabel = (seconds: number) =>
    seconds === 0
      ? t("remoteAdmin.backgroundLockNow")
      : t("remoteAdmin.backgroundLockMinutes", { count: seconds / 60 });
  const lastSeenFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage ?? i18n.language, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  const runningGames = useRunningGamesSnapshot();
  const games = runningGames.status === "loaded" ? runningGames.result.games : [];
  const [origin, setOrigin] = useState("");
  const [remoteSettings, setRemoteSettings] = useState<RemoteSettingsValue | null>(null);
  const [settingsLoadError, setSettingsLoadError] = useState("");
  const [port, setPort] = useState("");
  const [savedPort, setSavedPort] = useState<number | undefined>();
  const [portLoadError, setPortLoadError] = useState("");
  const [session, setSession] = useState<Session | null>(null);
  const [devices, setDevices] = useState<Device[] | null>(null);
  // Unix time in seconds, by device ID.
  const [lastConnected, setLastConnected] = useState<Record<string, number>>({});
  const [pin, setPin] = useState<{ value: string; kind: DeviceKind; expiresAt: number } | null>(null);
  const [passkeys, setPasskeys] = useState<Passkey[] | null>(null);
  const [peers, setPeers] = useState<Peer[] | null>(null);
  const [peerOrigin, setPeerOrigin] = useState("");
  const [peerPin, setPeerPin] = useState("");
  // The registration window, which closes once a passkey is added to the count it opened with.
  const [passkeyRegistration, setPasskeyRegistration] = useState<{ endsAt: number; count: number } | null>(null);
  const [now, setNow] = useState(Date.now);
  const [busy, setBusy] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const [copyStatus, setCopyStatus] = useState<"" | "copied" | "error">("");
  const [downloadError, setDownloadError] = useState(false);
  const errorKey = remoteErrorKey(error);
  const refreshing = useRef<Promise<void> | null>(null);
  const operating = useRef(false);
  const unsupported = useRef(false);
  const mounted = useRef(false);

  async function loadPort() {
    try {
      const current = await invoke<number>("get_remote_port");
      if (mounted.current) {
        setSavedPort(current);
        setPort(String(current));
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
        setOrigin(current.origin);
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
        if (!current) {
          setDevices(null);
          setPasskeys(null);
          setPin(null);
          setPasskeyRegistration(null);
          return;
        }
        try {
          const currentDevices = await invoke<Device[]>("list_remote_devices");
          if (mounted.current) setDevices(currentDevices);
          const currentPasskeys = await invoke<Passkey[]>("list_remote_passkeys");
          if (mounted.current) setPasskeys(currentPasskeys);
          try {
            const connected = await invoke<Record<string, number>>("get_remote_last_connected");
            if (mounted.current) setLastConnected(connected);
          } catch (reason) {
            console.error("Failed to load remote device connections:", reason);
          }
        } catch (reason) {
          console.error("Failed to load remote devices:", reason);
          if (mounted.current) {
            setDevices(null);
            setError(String(reason));
          }
        }
      } catch (reason) {
        console.error("Failed to refresh remote status:", reason);
        if (mounted.current) {
          unsupported.current = reason === "unsupported_platform";
          setDevices(null);
          setPin(null);
          setLoaded(false);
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
      setNow(Date.now());
      if (!operating.current && !unsupported.current) void refresh();
    }, 1000);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  // Checking the other PCs takes a moment, so it is done when the service starts and on request
  // rather than with every refresh.
  async function loadPeers() {
    const current = await invoke<Peer[]>("list_remote_peers");
    if (mounted.current) setPeers(current);
  }

  const serviceAvailable = session !== null && loaded;
  useEffect(() => {
    if (!serviceAvailable) {
      setPeers(null);
      return;
    }
    loadPeers().catch((reason: unknown) => {
      console.error("Failed to load remote peers:", reason);
      if (mounted.current) setError(String(reason));
    });
  }, [serviceAvailable]);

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
      setError(String(reason));
    } finally {
      operating.current = false;
      setBusy(false);
    }
  }

  const seconds = pin ? Math.max(0, Math.ceil((pin.expiresAt - now) / 1000)) : 0;
  const passkeySeconds =
    passkeyRegistration && passkeys?.length === passkeyRegistration.count
      ? Math.max(0, Math.ceil((passkeyRegistration.endsAt - now) / 1000))
      : 0;
  const validPort = /^[0-9]+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535;
  const parsedPort = Number(port);
  const portChanged = savedPort !== undefined && validPort && parsedPort !== savedPort;
  const canStart = remoteSettings !== null && savedPort !== undefined && validPort && !portChanged;
  const forwardPort = session && loaded ? session.port : savedPort;
  const configuredOrigin = session && loaded ? session.origin : remoteSettings?.origin;
  const commandSettingsChanged =
    !session &&
    ((remoteSettings !== null && origin !== remoteSettings.origin) ||
      (savedPort !== undefined && (!validPort || portChanged)));
  const httpsPort = configuredOrigin === undefined ? null : serveHttpsPort(configuredOrigin);
  const serveCommand =
    loaded && forwardPort !== undefined && httpsPort !== null
      ? `tailscale serve --bg --https=${httpsPort} http://127.0.0.1:${forwardPort}`
      : null;
  const currentServeCommand = useRef(serveCommand);
  currentServeCommand.current = serveCommand;

  useEffect(() => {
    setCopyStatus("");
  }, [serveCommand]);

  async function copyServeCommand() {
    if (!serveCommand) return;
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard API unavailable");
      await navigator.clipboard.writeText(serveCommand);
      if (mounted.current && currentServeCommand.current === serveCommand) setCopyStatus("copied");
    } catch (reason) {
      console.error("Failed to copy Tailscale Serve command:", reason);
      if (mounted.current && currentServeCommand.current === serveCommand) setCopyStatus("error");
    }
  }

  async function openDownloadPage(url: string) {
    setDownloadError(false);
    try {
      await openUrl(url);
    } catch (reason) {
      console.error("Failed to open software download page:", reason);
      if (mounted.current) setDownloadError(true);
    }
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("remoteAdmin.title")}</h2>
      <p className="text-sm text-muted-foreground">{t("remoteAdmin.overview")}</p>
      <p className="text-sm text-muted-foreground">{t("remoteAdmin.webrtcRoute")}</p>
      <p className="text-sm text-muted-foreground">{t("remoteAdmin.foregroundNudge")}</p>
      {settingsLoadError && (
        <div role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.settingsLoadError")}: {settingsLoadError}{" "}
          <Button type="button" variant="outline" onClick={() => void loadRemoteSettings()}>
            {t("remoteAdmin.retryPort")}
          </Button>
        </div>
      )}
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.requiredSoftware")}</h3>
        <ul className="space-y-2 text-sm">
          {requiredSoftware.map((software) => (
            <li key={software.name}>
              <p className="font-medium">{software.name}</p>
              <p className="text-muted-foreground">{t(software.description)}</p>
              <button
                type="button"
                className="inline-flex items-center gap-1 break-all text-left underline"
                onClick={() => void openDownloadPage(software.url)}
              >
                {software.url} <ExternalLink aria-hidden="true" size={14} />
              </button>
            </li>
          ))}
        </ul>
        {downloadError && (
          <p role="alert" className="text-sm text-destructive">
            {t("remoteAdmin.downloadError")}
          </p>
        )}
      </section>
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.service")}</h3>
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.autoStartDescription")}</p>
        <p className="text-sm">
          {t("remoteAdmin.status")}:{" "}
          {t(
            !loaded ? "remoteAdmin.statusUnknown" : session ? "remoteAdmin.statusRunning" : "remoteAdmin.statusStopped",
          )}
        </p>
        {session && loaded && (
          <>
            {session.gameId ? (
              <p className="text-sm">
                {t("remoteAdmin.activeGame")}:{" "}
                {games.find((game) => game.gameId === session.gameId)?.title || session.gameId}
              </p>
            ) : (
              <p className="text-sm">{t("remoteAdmin.pairingOnlyActive")}</p>
            )}
            {session.hubOnly && <p className="text-sm text-muted-foreground">{t("remoteAdmin.hubOnly")}</p>}
            {session.gameId && runningGames.status === "error" && (
              <p role="alert" className="text-sm text-destructive">
                {t("remoteAdmin.gamesError")}
              </p>
            )}
            {session.streamError && (
              <p role="alert" className="break-all text-sm text-destructive">
                {t("remoteAdmin.streamError")}: {session.streamError}
              </p>
            )}
            {session.focusFailed && (
              <p role="alert" className="text-sm text-destructive">
                {t("remoteAdmin.focusFailed")}
              </p>
            )}
          </>
        )}
        <div className="flex flex-wrap gap-2">
          {!session && (
            <Button
              type="button"
              disabled={busy || !loaded || !canStart || !origin}
              onClick={() =>
                void run(async () => {
                  await invoke("start_remote", { gameId: null, origin });
                  setRemoteSettings((current) => current && { ...current, enabled: true, origin });
                })
              }
            >
              {t("remoteAdmin.enable")}
            </Button>
          )}
          {(session || remoteSettings?.enabled) && (
            <Button
              type="button"
              variant="outline"
              disabled={busy || (!loaded && !session)}
              onClick={() =>
                void run(async () => {
                  await invoke("stop_remote");
                  setRemoteSettings((current) => current && { ...current, enabled: false });
                  setPin(null);
                })
              }
            >
              {t("remoteAdmin.stop")}
            </Button>
          )}
        </div>
      </section>
      <section className="space-y-3 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.connectionSettings")}</h3>
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.security")}</p>
        <div className="flex items-center justify-between gap-4">
          <div className="space-y-1">
            <label htmlFor="remote-notify-connections" className="text-sm">
              {t("remoteAdmin.notifyConnections")}
            </label>
            <p className="text-sm text-muted-foreground">{t("remoteAdmin.notifyConnectionsDescription")}</p>
          </div>
          <Switch.Root
            id="remote-notify-connections"
            checked={remoteSettings?.notifyConnections ?? false}
            disabled={busy || !remoteSettings}
            onCheckedChange={(enabled) =>
              void run(async () => {
                await invoke("set_remote_connection_notifications", { enabled });
                setRemoteSettings((current) => current && { ...current, notifyConnections: enabled });
              })
            }
            className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
          >
            <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
          </Switch.Root>
        </div>
        {!session && (
          <div className="space-y-1">
            <label htmlFor="remote-origin" className="text-sm">
              {t("remoteAdmin.origin")}
            </label>
            <div className="flex items-center gap-2">
              <Input
                id="remote-origin"
                type="url"
                placeholder="https://device.tailnet.ts.net"
                value={origin}
                disabled={busy || !loaded || !remoteSettings}
                onChange={(event) => setOrigin(event.currentTarget.value)}
              />
              <Button
                type="button"
                variant="outline"
                disabled={busy || !loaded || !remoteSettings || !origin || origin === remoteSettings.origin}
                onClick={() =>
                  void run(async () => {
                    await invoke("set_remote_origin", { origin });
                    setRemoteSettings((current) => current && { ...current, origin });
                  })
                }
              >
                {t("remoteAdmin.saveOrigin")}
              </Button>
            </div>
          </div>
        )}
        {session && loaded && (
          <p className="break-all text-sm">
            {t("remoteAdmin.origin")}: {session.origin}
          </p>
        )}
        {!session && (
          <div className="space-y-1">
            <label htmlFor="remote-port" className="text-sm">
              {t("remoteAdmin.portSetting")}
            </label>
            <div className="flex items-center gap-2">
              <Input
                id="remote-port"
                type="text"
                inputMode="numeric"
                value={port}
                disabled={busy || !loaded || savedPort === undefined}
                aria-invalid={savedPort !== undefined && !validPort}
                onChange={(event) => setPort(event.currentTarget.value)}
              />
              <Button
                type="button"
                variant="outline"
                disabled={busy || !loaded || !portChanged}
                onClick={() =>
                  void run(async () => {
                    await invoke("set_remote_port", { port: parsedPort });
                    setSavedPort(parsedPort);
                  })
                }
              >
                {t("remoteAdmin.savePort")}
              </Button>
            </div>
            <p className="text-sm text-muted-foreground">{t("remoteAdmin.portDescription")}</p>
            {savedPort !== undefined && !validPort && (
              <p role="alert" className="text-sm text-destructive">
                {t("remoteAdmin.invalidPort")}
              </p>
            )}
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
        {session && loaded && (
          <p className="text-sm">
            {t("remoteAdmin.localPort")}: 127.0.0.1:{session.port}
          </p>
        )}
        {serveCommand && (
          <div className="space-y-1">
            <label htmlFor="remote-serve-command" className="text-sm">
              {t("remoteAdmin.serveCommand")}
            </label>
            <p className="text-sm text-muted-foreground">{t("remoteAdmin.serveCommandDescription")}</p>
            <div className="flex flex-wrap items-center gap-2">
              <Input
                id="remote-serve-command"
                className="min-w-0 flex-1 font-mono"
                readOnly
                value={serveCommand}
                onFocus={(event) => event.currentTarget.select()}
              />
              <Button type="button" variant="outline" onClick={() => void copyServeCommand()}>
                {t("remoteAdmin.copyCommand")}
              </Button>
            </div>
            {commandSettingsChanged && (
              <p role="status" className="text-sm text-muted-foreground">
                {t("remoteAdmin.serveCommandUnsaved")}
              </p>
            )}
            {copyStatus === "copied" && (
              <p role="status" className="text-sm">
                {t("remoteAdmin.commandCopied")}
              </p>
            )}
            {copyStatus === "error" && (
              <p role="alert" className="text-sm text-destructive">
                {t("remoteAdmin.commandCopyError")}
              </p>
            )}
          </div>
        )}
        {loaded && forwardPort !== undefined && configuredOrigin !== undefined && httpsPort === null && (
          <p role="alert" className="text-sm text-destructive">
            {t("remoteAdmin.serveCommandUnavailable")}
          </p>
        )}
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.serve")}</p>
      </section>
      {session && loaded && (
        <section className="space-y-2 border-t pt-4">
          <h3 className="text-sm font-semibold">{t("remoteAdmin.devices")}</h3>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.pairingDescription")}</p>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.hubPinDescription")}</p>
          <div className="flex flex-wrap gap-2">
            {(["device", "hub"] as const).map((kind) => (
              <Button
                key={kind}
                type="button"
                variant={kind === "device" ? "default" : "outline"}
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    const result = await invoke<Pin>("begin_remote_pairing", { kind });
                    const time = Date.now();
                    setNow(time);
                    setPin({ value: result.pin, kind, expiresAt: time + result.expires_in_seconds * 1000 });
                  })
                }
              >
                {t(kind === "device" ? "remoteAdmin.createPin" : "remoteAdmin.createHubPin")}
              </Button>
            ))}
          </div>
          {pin && seconds > 0 && (
            <p className="text-sm">
              {t(pin.kind === "device" ? "remoteAdmin.pin" : "remoteAdmin.hubPin")}: <strong>{pin.value}</strong> (
              {t("remoteAdmin.expires", { seconds })})
            </p>
          )}
          <div className="space-y-2">
            {devices?.length === 0 && <p className="text-sm text-muted-foreground">{t("remoteAdmin.noDevices")}</p>}
            {devices?.map((device) => (
              <div key={device.id} className="flex items-center justify-between gap-2">
                <div className="min-w-0 space-y-1">
                  <p className="break-all text-sm">
                    {device.name}
                    {device.kind === "hub" && (
                      <span className="ml-2 rounded border px-1 text-xs text-muted-foreground">
                        {t("remoteAdmin.hubDevice")}
                      </span>
                    )}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {lastConnected[device.id] === undefined
                      ? t("remoteAdmin.lastSeenUnknown")
                      : t("remoteAdmin.lastSeen", { time: lastSeenFormat.format(lastConnected[device.id] * 1000) })}
                  </p>
                  {device.kind !== "hub" && (
                    <label className="flex items-center gap-2 text-xs">
                      <Switch.Root
                        checked={device.unlock === "passkey"}
                        disabled={busy}
                        onCheckedChange={(enabled) =>
                          void run(async () => {
                            await invoke("set_remote_device_unlock", {
                              id: device.id,
                              method: enabled ? "passkey" : "none",
                            });
                          })
                        }
                        className="inline-flex h-4 w-7 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
                      >
                        <Switch.Thumb className="size-3 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-3" />
                      </Switch.Root>
                      {t("remoteAdmin.requirePasskey")}
                    </label>
                  )}
                  {device.kind !== "hub" && device.unlock === "passkey" && (
                    <label className="flex items-center gap-2 text-xs">
                      {t("remoteAdmin.backgroundLock")}
                      <select
                        value={device.background_lock_seconds}
                        disabled={busy}
                        onChange={(event) => {
                          const seconds = Number(event.target.value);
                          void run(async () => {
                            await invoke("set_remote_device_background_lock", { id: device.id, seconds });
                          });
                        }}
                        className="h-7 rounded-md border border-input bg-background px-2 text-xs"
                      >
                        {BACKGROUND_LOCK_CHOICES.map((seconds) => (
                          <option key={seconds} value={seconds}>
                            {backgroundLockLabel(seconds)}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await invoke("revoke_remote_device", { id: device.id });
                    })
                  }
                >
                  {t("remoteAdmin.revoke")}
                </Button>
              </div>
            ))}
          </div>
        </section>
      )}
      {session && loaded && (
        <section className="space-y-2 border-t pt-4">
          <h3 className="text-sm font-semibold">{t("remoteAdmin.peers")}</h3>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.peersDescription")}</p>
          <div className="flex flex-wrap items-center gap-2">
            <Input
              id="remote-peer-origin"
              type="url"
              className="min-w-0 flex-1"
              placeholder="https://other.tailnet.ts.net"
              aria-label={t("remoteAdmin.peerOrigin")}
              value={peerOrigin}
              disabled={busy}
              onChange={(event) => setPeerOrigin(event.currentTarget.value)}
            />
            <Input
              id="remote-peer-pin"
              type="text"
              inputMode="numeric"
              className="w-32"
              placeholder={t("remoteAdmin.hubPin")}
              aria-label={t("remoteAdmin.hubPin")}
              value={peerPin}
              disabled={busy}
              onChange={(event) => setPeerPin(event.currentTarget.value)}
            />
            <Button
              type="button"
              disabled={busy || !peerOrigin || !peerPin}
              onClick={() =>
                void run(async () => {
                  await invoke("add_remote_peer", { origin: peerOrigin, pin: peerPin });
                  setPeerOrigin("");
                  setPeerPin("");
                  await loadPeers();
                })
              }
            >
              {t("remoteAdmin.addPeer")}
            </Button>
          </div>
          <div className="space-y-2">
            {peers?.length === 0 && <p className="text-sm text-muted-foreground">{t("remoteAdmin.noPeers")}</p>}
            {peers?.map((peer) => (
              <div key={peer.id} className="flex items-center justify-between gap-2">
                <div className="min-w-0 space-y-1">
                  <p className="break-all text-sm">{peer.name}</p>
                  <p className="break-all text-xs text-muted-foreground">{peer.origin}</p>
                  <p className={peer.status === "ok" ? "text-xs" : "text-xs text-destructive"}>
                    {t(
                      `remoteAdmin.peerStatus.${(PEER_STATUSES as readonly string[]).includes(peer.status) ? peer.status : "peer_invalid_response"}`,
                    )}
                  </p>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await invoke("remove_remote_peer", { id: peer.id });
                      await loadPeers();
                    })
                  }
                >
                  {t("remoteAdmin.removePeer")}
                </Button>
              </div>
            ))}
          </div>
          {peers !== null && peers.length > 0 && (
            <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void run(loadPeers)}>
              {t("remoteAdmin.checkPeers")}
            </Button>
          )}
        </section>
      )}
      {session && loaded && (
        <section className="space-y-2 border-t pt-4">
          <h3 className="text-sm font-semibold">{t("remoteAdmin.passkeys")}</h3>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.passkeysDescription")}</p>
          <Button
            type="button"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const result = await invoke<{ expires_in_seconds: number }>("accept_remote_passkey");
                const current = await invoke<Passkey[]>("list_remote_passkeys");
                const time = Date.now();
                setNow(time);
                setPasskeys(current);
                setPasskeyRegistration({ endsAt: time + result.expires_in_seconds * 1000, count: current.length });
              })
            }
          >
            {t("remoteAdmin.acceptPasskey")}
          </Button>
          {passkeySeconds > 0 && (
            <p className="text-sm">{t("remoteAdmin.passkeyRegistrationOpen", { seconds: passkeySeconds })}</p>
          )}
          <div className="space-y-2">
            {passkeys?.length === 0 && <p className="text-sm text-muted-foreground">{t("remoteAdmin.noPasskeys")}</p>}
            {passkeys?.map((passkey) => (
              <div key={passkey.id} className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <p className="break-all text-sm">{t("remoteAdmin.passkeyName", { name: passkey.name })}</p>
                  <p className="text-xs text-muted-foreground">
                    {t("remoteAdmin.passkeyDates", {
                      created: lastSeenFormat.format(passkey.created_at * 1000),
                      used:
                        passkey.last_used_at === null
                          ? t("remoteAdmin.passkeyNeverUsed")
                          : lastSeenFormat.format(passkey.last_used_at * 1000),
                    })}
                  </p>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await invoke("delete_remote_passkey", { id: passkey.id });
                    })
                  }
                >
                  {t("remoteAdmin.deletePasskey")}
                </Button>
              </div>
            ))}
          </div>
        </section>
      )}
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("remoteAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
    </section>
  );
}
