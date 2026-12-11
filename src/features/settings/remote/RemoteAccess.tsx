import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ConfirmButton } from "./ConfirmButton";
import { DeviceLockSettings } from "./DeviceLockSettings";
import { remoteErrorKey } from "./remoteError";
import { peerStatusKey, useRemoteAccess } from "./useRemoteAccess";

/** The devices, other PCs and passkeys of this PC's running remote. */
export function RemoteAccess() {
  const { t, i18n } = useTranslation();
  const access = useRemoteAccess(false);
  const { devices, lastConnected, peers, passkeys, pin, passkeySeconds, busy, error } = access;
  const lastSeenFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage ?? i18n.language, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  const [peerOrigin, setPeerOrigin] = useState("");
  const [peerPin, setPeerPin] = useState("");
  const errorKey = remoteErrorKey(error);

  return (
    <>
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
              onClick={() => void access.createPin(kind)}
            >
              {t(kind === "device" ? "remoteAdmin.createPin" : "remoteAdmin.createHubPin")}
            </Button>
          ))}
        </div>
        {/* No space after the PIN: double-clicking the PIN on Windows would select it too. */}
        {pin && (
          <p className="text-sm">
            {t(pin.kind === "device" ? "remoteAdmin.pin" : "remoteAdmin.hubPin")}:{" "}
            <strong className="mr-1">{pin.value}</strong>({t("remoteAdmin.expires", { seconds: pin.seconds })})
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
                      {t("remoteAdmin.hubDevice")}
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
                  <DeviceLockSettings
                    device={device}
                    disabled={busy}
                    onUnlockChange={(method) => void access.setUnlock(device.id, method)}
                    onBackgroundLockChange={(seconds) => void access.setBackgroundLock(device.id, seconds)}
                  />
                )}
              </div>
              <ConfirmButton
                label={t("remoteAdmin.revoke")}
                title={t("remoteAdmin.confirm.revokeTitle", { name: device.name })}
                description={t(
                  device.kind === "hub" ? "remoteAdmin.confirm.revokeHub" : "remoteAdmin.confirm.revokeDevice",
                )}
                disabled={busy}
                onConfirm={() => void access.revokeDevice(device.id)}
              />
            </div>
          ))}
        </div>
      </section>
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
            maxLength={6}
            autoComplete="off"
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
              void access.addPeer(peerOrigin, peerPin).then((added) => {
                if (!added) return;
                setPeerOrigin("");
                setPeerPin("");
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
                  {t(peerStatusKey(peer.status))}
                </p>
              </div>
              <ConfirmButton
                label={t("remoteAdmin.revoke")}
                title={t("remoteAdmin.confirm.revokeTitle", { name: peer.name })}
                description={t("remoteAdmin.confirm.removePeer")}
                disabled={busy}
                onConfirm={() => void access.removePeer(peer.id)}
              />
            </div>
          ))}
        </div>
        {peers !== null && peers.length > 0 && (
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void access.checkPeers()}>
            {t("remoteAdmin.checkPeers")}
          </Button>
        )}
      </section>
      <section className="space-y-2 border-t pt-4">
        <h3 className="text-sm font-semibold">{t("remoteAdmin.passkeys")}</h3>
        <p className="text-sm [word-break:auto-phrase] text-muted-foreground">{t("remoteAdmin.passkeysDescription")}</p>
        <Button type="button" disabled={busy} onClick={() => void access.acceptPasskey()}>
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
              <ConfirmButton
                label={t("remoteAdmin.revoke")}
                title={t("remoteAdmin.confirm.deletePasskeyTitle", { name: passkey.name })}
                description={t("remoteAdmin.confirm.deletePasskey")}
                disabled={busy}
                onConfirm={() => void access.deletePasskey(passkey.id)}
              />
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
