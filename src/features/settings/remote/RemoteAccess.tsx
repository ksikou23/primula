import { useEffect, useRef, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { remoteErrorKey } from "./remoteError";

/**
 * A hub is another PC's Primula that shows this PC's games among its own. An admin is a PC that
 * manages a relay, and is found only on a relay.
 */
type DeviceKind = "device" | "hub" | "admin";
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

const PIN_LABELS = {
  device: { create: "remoteAdmin.createPin", pin: "remoteAdmin.pin" },
  hub: { create: "remoteAdmin.createHubPin", pin: "remoteAdmin.hubPin" },
  admin: { create: "relayAdmin.createAdminPin", pin: "relayAdmin.adminPin" },
} as const;

/**
 * The devices, other PCs and passkeys of a running remote: this PC's own, or, with `relay`, those
 * of the relay this PC manages, which takes the same commands over the network.
 */
export function RemoteAccess({ relay }: { relay: boolean }) {
  const { t, i18n } = useTranslation();
  const backgroundLockLabel = (seconds: number) =>
    seconds === 0
      ? t("remoteAdmin.backgroundLockNow")
      : t("remoteAdmin.backgroundLockMinutes", { count: seconds / 60 });
  const lastSeenFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage ?? i18n.language, {
    dateStyle: "medium",
    timeStyle: "short",
  });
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
  const [error, setError] = useState("");
  const errorKey = remoteErrorKey(error);
  const refreshing = useRef<Promise<void> | null>(null);
  const operating = useRef(false);
  const mounted = useRef(false);
  const pinKinds: DeviceKind[] = relay ? ["device", "admin"] : ["device", "hub"];
  const idPrefix = relay ? "relay" : "remote";

  function refresh(): Promise<void> {
    if (refreshing.current) return refreshing.current;
    const request = (async () => {
      try {
        const currentDevices = await invoke<Device[]>("list_remote_devices", { relay });
        if (mounted.current) setDevices(currentDevices);
        const currentPasskeys = await invoke<Passkey[]>("list_remote_passkeys", { relay });
        if (mounted.current) setPasskeys(currentPasskeys);
        try {
          const connected = await invoke<Record<string, number>>("get_remote_last_connected", { relay });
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
    })();
    refreshing.current = request;
    void request.finally(() => {
      if (refreshing.current === request) refreshing.current = null;
    });
    return request;
  }

  // Checking the other PCs takes a moment, so it is done when shown and on request rather than
  // with every refresh.
  async function loadPeers() {
    const current = await invoke<Peer[]>("list_remote_peers", { relay });
    if (mounted.current) setPeers(current);
  }

  useEffect(() => {
    mounted.current = true;
    void refresh();
    loadPeers().catch((reason: unknown) => {
      console.error("Failed to load remote peers:", reason);
      if (mounted.current) setError(String(reason));
    });
    // A relay is asked over the network, so less often than this PC's own remote.
    const refreshEvery = relay ? 5 : 1;
    let ticks = 0;
    const timer = window.setInterval(() => {
      setNow(Date.now());
      ticks += 1;
      if (ticks % refreshEvery === 0 && !operating.current) void refresh();
    }, 1000);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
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
      if (mounted.current) setError(String(reason));
    } finally {
      operating.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  const seconds = pin ? Math.max(0, Math.ceil((pin.expiresAt - now) / 1000)) : 0;
  const passkeySeconds =
    passkeyRegistration && passkeys?.length === passkeyRegistration.count
      ? Math.max(0, Math.ceil((passkeyRegistration.endsAt - now) / 1000))
      : 0;

  return (
    <>
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.devices")}</h3>
        <p className="text-sm text-muted-foreground">
          {t(relay ? "relayAdmin.pairingDescription" : "remoteAdmin.pairingDescription")}
        </p>
        <p className="text-sm text-muted-foreground">
          {t(relay ? "relayAdmin.adminPinDescription" : "remoteAdmin.hubPinDescription")}
        </p>
        <div className="flex flex-wrap gap-2">
          {pinKinds.map((kind) => (
            <Button
              key={kind}
              type="button"
              variant={kind === "device" ? "default" : "outline"}
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const result = await invoke<Pin>("begin_remote_pairing", { kind, relay });
                  const time = Date.now();
                  setNow(time);
                  setPin({ value: result.pin, kind, expiresAt: time + result.expires_in_seconds * 1000 });
                })
              }
            >
              {t(PIN_LABELS[kind].create)}
            </Button>
          ))}
        </div>
        {pin && seconds > 0 && (
          <p className="text-sm">
            {t(PIN_LABELS[pin.kind].pin)}: <strong>{pin.value}</strong> ({t("remoteAdmin.expires", { seconds })})
          </p>
        )}
        <div className="space-y-2">
          {devices?.length === 0 && <p className="text-sm text-muted-foreground">{t("remoteAdmin.noDevices")}</p>}
          {devices?.map((device) => (
            <div key={device.id} className="flex items-center justify-between gap-2">
              <div className="min-w-0 space-y-1">
                <p className="break-all text-sm">
                  {device.name}
                  {device.kind !== "device" && (
                    <span className="ml-2 rounded border px-1 text-xs text-muted-foreground">
                      {t(device.kind === "hub" ? "remoteAdmin.hubDevice" : "relayAdmin.adminDevice")}
                    </span>
                  )}
                </p>
                <p className="text-xs text-muted-foreground">
                  {lastConnected[device.id] === undefined
                    ? t("remoteAdmin.lastSeenUnknown")
                    : t("remoteAdmin.lastSeen", { time: lastSeenFormat.format(lastConnected[device.id] * 1000) })}
                </p>
                {/* A PC has no lock of its own here: only devices that people use the remote from. */}
                {device.kind === "device" && (
                  <label className="flex items-center gap-2 text-xs">
                    <Switch.Root
                      checked={device.unlock === "passkey"}
                      disabled={busy}
                      onCheckedChange={(enabled) =>
                        void run(async () => {
                          await invoke("set_remote_device_unlock", {
                            id: device.id,
                            method: enabled ? "passkey" : "none",
                            relay,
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
                {device.kind === "device" && device.unlock === "passkey" && (
                  <label className="flex items-center gap-2 text-xs">
                    {t("remoteAdmin.backgroundLock")}
                    <select
                      value={device.background_lock_seconds}
                      disabled={busy}
                      onChange={(event) => {
                        const seconds = Number(event.target.value);
                        void run(async () => {
                          await invoke("set_remote_device_background_lock", { id: device.id, seconds, relay });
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
                    await invoke("revoke_remote_device", { id: device.id, relay });
                  })
                }
              >
                {t("remoteAdmin.revoke")}
              </Button>
            </div>
          ))}
        </div>
      </section>
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.peers")}</h3>
        <p className="text-sm text-muted-foreground">
          {t(relay ? "relayAdmin.peersDescription" : "remoteAdmin.peersDescription")}
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Input
            id={`${idPrefix}-peer-origin`}
            type="url"
            className="min-w-0 flex-1"
            placeholder="https://other.tailnet.ts.net"
            aria-label={t("remoteAdmin.peerOrigin")}
            value={peerOrigin}
            disabled={busy}
            onChange={(event) => setPeerOrigin(event.currentTarget.value)}
          />
          <Input
            id={`${idPrefix}-peer-pin`}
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
                await invoke("add_remote_peer", { origin: peerOrigin, pin: peerPin, relay });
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
                    await invoke("remove_remote_peer", { id: peer.id, relay });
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
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.passkeys")}</h3>
        <p className="text-sm text-muted-foreground">{t("remoteAdmin.passkeysDescription")}</p>
        <Button
          type="button"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const result = await invoke<{ expires_in_seconds: number }>("accept_remote_passkey", { relay });
              const current = await invoke<Passkey[]>("list_remote_passkeys", { relay });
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
                    await invoke("delete_remote_passkey", { id: passkey.id, relay });
                  })
                }
              >
                {t("remoteAdmin.deletePasskey")}
              </Button>
            </div>
          ))}
        </div>
      </section>
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("remoteAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
    </>
  );
}
