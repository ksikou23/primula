import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

/**
 * A hub is another PC's Primula that shows this PC's games among its own. An admin is a PC that
 * manages a relay, and is found only on a relay.
 */
export type DeviceKind = "device" | "hub" | "admin";
export type Device = {
  id: string;
  name: string;
  kind: DeviceKind;
  unlock: "none" | "passkey";
  background_lock_seconds: number;
};

/** Another PC whose games this PC shows among its own, and whether it answered when checked. */
export type Peer = { id: string; name: string; origin: string; status: string };
const PEER_STATUSES = [
  "ok",
  "peer_unreachable",
  "peer_rejected",
  "peer_protocol_mismatch",
  "peer_unavailable",
  "peer_invalid_response",
] as const;

export function peerStatusKey(status: string): `remoteAdmin.peerStatus.${(typeof PEER_STATUSES)[number]}` {
  const known = PEER_STATUSES.find((item) => item === status);
  return `remoteAdmin.peerStatus.${known ?? "peer_invalid_response"}`;
}

// Times are Unix seconds.
export type Passkey = { id: string; name: string; created_at: number; last_used_at: number | null };
type Pin = { pin: string; expires_in_seconds: number };

/**
 * The devices, other PCs and passkeys of a running remote: this PC's own, or, with `relay`, those
 * of the relay this PC manages, which takes the same commands over the network.
 */
export function useRemoteAccess(relay: boolean) {
  const [devices, setDevices] = useState<Device[] | null>(null);
  // Unix time in seconds, by device ID.
  const [lastConnected, setLastConnected] = useState<Record<string, number>>({});
  // `knownIds` are the devices registered when the PIN was issued: another one has used the PIN up.
  const [pin, setPin] = useState<{
    value: string;
    kind: DeviceKind;
    expiresAt: number;
    knownIds: string[] | null;
  } | null>(null);
  const [passkeys, setPasskeys] = useState<Passkey[] | null>(null);
  const [peers, setPeers] = useState<Peer[] | null>(null);
  // The registration window, which closes once a passkey is added to the count it opened with.
  const [passkeyRegistration, setPasskeyRegistration] = useState<{ endsAt: number; count: number } | null>(null);
  const [now, setNow] = useState(Date.now);
  const [busy, setBusy] = useState(false);
  // An operation's error stays until the next one, and a loading error until loading succeeds.
  const [operationError, setOperationError] = useState("");
  const [refreshError, setRefreshError] = useState("");
  const [peersError, setPeersError] = useState("");
  const refreshing = useRef<Promise<void> | null>(null);
  const loadingPeers = useRef(false);
  const peersFailed = useRef(false);
  const operating = useRef(false);
  const mounted = useRef(false);

  function refresh(): Promise<void> {
    if (refreshing.current) return refreshing.current;
    const request = (async () => {
      try {
        const currentDevices = await invoke<Device[]>("list_remote_devices", { relay });
        if (mounted.current) setDevices(currentDevices);
        const currentPasskeys = await invoke<Passkey[]>("list_remote_passkeys", { relay });
        if (mounted.current) {
          setPasskeys(currentPasskeys);
          setRefreshError("");
          if (peersFailed.current) void loadPeersInBackground();
        }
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
          setRefreshError(String(reason));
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
    peersFailed.current = false;
    if (mounted.current) {
      setPeers(current);
      setPeersError("");
    }
  }

  async function loadPeersInBackground() {
    if (loadingPeers.current) return;
    loadingPeers.current = true;
    try {
      await loadPeers();
    } catch (reason) {
      console.error("Failed to load remote peers:", reason);
      peersFailed.current = true;
      if (mounted.current) setPeersError(String(reason));
    } finally {
      loadingPeers.current = false;
    }
  }

  useEffect(() => {
    mounted.current = true;
    // This PC's remote answers one command at a time, and checking the other PCs can take seconds,
    // so the devices and passkeys are loaded first.
    void refresh().then(() => {
      if (mounted.current) void loadPeersInBackground();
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
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `relay` is fixed for each caller
  }, []);

  /** Runs one operation at a time, and tells whether it succeeded. */
  async function run(action: () => Promise<void>): Promise<boolean> {
    if (operating.current) return false;
    operating.current = true;
    setBusy(true);
    setOperationError("");
    try {
      await refreshing.current;
      await action();
      await refresh();
      return true;
    } catch (reason) {
      console.error("Remote operation failed:", reason);
      if (mounted.current) setOperationError(String(reason));
      return false;
    } finally {
      operating.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  const pinSeconds = pin ? Math.max(0, Math.ceil((pin.expiresAt - now) / 1000)) : 0;
  const pinUsed = pin?.knownIds && devices?.some((device) => !pin.knownIds!.includes(device.id));
  const passkeySeconds =
    passkeyRegistration && passkeys?.length === passkeyRegistration.count
      ? Math.max(0, Math.ceil((passkeyRegistration.endsAt - now) / 1000))
      : 0;

  return {
    devices,
    lastConnected,
    peers,
    passkeys,
    busy,
    error: operationError || refreshError || peersError,
    /** The PIN to enter on another device, while it can be used. */
    pin: pin && pinSeconds > 0 && !pinUsed ? { value: pin.value, kind: pin.kind, seconds: pinSeconds } : null,
    /** How long a passkey can still be registered, or 0. */
    passkeySeconds,
    createPin: (kind: DeviceKind) =>
      run(async () => {
        const result = await invoke<Pin>("begin_remote_pairing", { kind, relay });
        const time = Date.now();
        setNow(time);
        setPin({
          value: result.pin,
          kind,
          expiresAt: time + result.expires_in_seconds * 1000,
          knownIds: devices && devices.map((device) => device.id),
        });
      }),
    setUnlock: (id: string, method: Device["unlock"]) =>
      run(() => invoke("set_remote_device_unlock", { id, method, relay })),
    setBackgroundLock: (id: string, seconds: number) =>
      run(() => invoke("set_remote_device_background_lock", { id, seconds, relay })),
    revokeDevice: (id: string) => run(() => invoke("revoke_remote_device", { id, relay })),
    addPeer: (origin: string, peerPin: string) =>
      run(async () => {
        await invoke("add_remote_peer", { origin, pin: peerPin, relay });
        await loadPeers();
      }),
    removePeer: (id: string) =>
      run(async () => {
        await invoke("remove_remote_peer", { id, relay });
        await loadPeers();
      }),
    checkPeers: () => run(loadPeers),
    acceptPasskey: () =>
      run(async () => {
        const result = await invoke<{ expires_in_seconds: number }>("accept_remote_passkey", { relay });
        const current = await invoke<Passkey[]>("list_remote_passkeys", { relay });
        const time = Date.now();
        setNow(time);
        setPasskeys(current);
        setPasskeyRegistration({ endsAt: time + result.expires_in_seconds * 1000, count: current.length });
      }),
    deletePasskey: (id: string) => run(() => invoke("delete_remote_passkey", { id, relay })),
  };
}
