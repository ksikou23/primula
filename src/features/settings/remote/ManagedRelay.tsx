import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, KeyRound, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { Tabs, TabsContent, TabsIndicator, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ConfirmButton } from "./ConfirmButton";
import { DeviceLockSettings } from "./DeviceLockSettings";
import { RemoteAuditLog } from "./RemoteAuditLog";
import { remoteErrorKey } from "./remoteError";
import { peerStatusKey, useRemoteAccess } from "./useRemoteAccess";

const relayTabs = [
  { value: "devices", titleKey: "relayAdmin.tabs.devices" },
  { value: "peers", titleKey: "relayAdmin.tabs.peers" },
  { value: "admin", titleKey: "relayAdmin.tabs.admin" },
  { value: "log", titleKey: "remoteAdmin.auditLog.title" },
] as const;

/** A titled section with its main button beside the title. */
function ActionSection({ title, action, children }: { title: string; action: ReactNode; children: ReactNode }) {
  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-base font-semibold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

/** The relay this PC manages: its devices, PCs, admins and log, each in a tab. */
export function ManagedRelay({
  origin,
  forgetting,
  onForget,
}: {
  origin: string;
  forgetting: boolean;
  onForget: () => void;
}) {
  const { t, i18n } = useTranslation();
  // Held above the tabs, so that a PIN is still shown after looking at another tab.
  const access = useRemoteAccess(true);
  const { devices, lastConnected, peers, passkeys, pin, passkeySeconds, error } = access;
  // `null` when the relay is too old to tell its version.
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const [addingPeer, setAddingPeer] = useState(false);
  const [peerOrigin, setPeerOrigin] = useState("");
  const [peerPin, setPeerPin] = useState("");
  const errorKey = remoteErrorKey(error);
  const connected = devices !== null;
  const disabled = access.busy || forgetting || !connected;
  const people = devices?.filter((device) => device.kind !== "admin");
  const admins = devices?.filter((device) => device.kind === "admin");
  const timeFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage ?? i18n.language, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  const lastSeen = (id: string) =>
    lastConnected[id] === undefined
      ? t("remoteAdmin.lastSeenUnknown")
      : t("remoteAdmin.lastSeen", { time: timeFormat.format(lastConnected[id] * 1000) });

  useEffect(() => {
    if (!connected) return;
    let current = true;
    invoke<string>("get_managed_relay_version")
      .then((value) => {
        if (current) setVersion(value);
      })
      .catch((reason: unknown) => {
        console.error("Failed to load the relay's version:", reason);
        if (current && String(reason) === "relay_invalid_response") setVersion(null);
      });
    return () => {
      current = false;
    };
  }, [connected]);

  /** The PIN just issued, with what to do with it. */
  const pinSteps = (kind: "device" | "admin") =>
    pin?.kind === kind && (
      <div className="space-y-2 rounded-md border border-primary/60 p-4">
        <p>{t(kind === "device" ? "relayAdmin.pairingSteps" : "relayAdmin.adminSteps")}</p>
        <p className="break-all font-mono">{origin}</p>
        {/* No space after the PIN: double-clicking the PIN on Windows would select it too. */}
        <p>
          {t(kind === "device" ? "remoteAdmin.pin" : "relayAdmin.adminPin")}:{" "}
          <strong className="mr-1 text-xl tabular-nums">{pin.value}</strong>(
          {t("remoteAdmin.expires", { seconds: pin.seconds })})
        </p>
      </div>
    );

  return (
    <div className="space-y-4">
      <div className="space-y-1 text-sm">
        <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <span className="flex items-center gap-2 font-medium">
            <span
              aria-hidden="true"
              className={`size-2 rounded-full ${connected ? "bg-primary" : error ? "bg-destructive" : "bg-muted-foreground"}`}
            />
            {t(connected ? "relayAdmin.connected" : error ? "relayAdmin.disconnected" : "relayAdmin.connecting")}
          </span>
          <span className="break-all">{origin}</span>
          {version && <span className="text-muted-foreground">v{version}</span>}
        </p>
        {version === null && (
          <p className="text-muted-foreground">
            {t("relayAdmin.version")}: {t("relayAdmin.versionUnknown")}
          </p>
        )}
      </div>
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("relayAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
      <Tabs
        defaultValue="devices"
        className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4 text-card-foreground"
      >
        <div className="space-y-2">
          <TabsList variant="line" className="relative w-fit">
            {relayTabs.map(({ value, titleKey }) => (
              <TabsTrigger key={value} value={value} className="flex-none px-3">
                {t(titleKey)}
              </TabsTrigger>
            ))}
            <TabsIndicator />
          </TabsList>
          <Separator className="bg-foreground/30" />
        </div>

        <TabsContent value="devices" className="space-y-8 p-2">
          <ActionSection
            title={t("remoteAdmin.devices")}
            action={
              <Button type="button" size="sm" disabled={disabled} onClick={() => void access.createPin("device")}>
                <Plus aria-hidden="true" />
                {t("relayAdmin.addDevice")}
              </Button>
            }
          >
            {pinSteps("device")}
            {people?.length === 0 && <p className="text-muted-foreground">{t("remoteAdmin.noDevices")}</p>}
            {people && people.length > 0 && (
              <ul className="divide-y rounded-md border">
                {people.map((device) => (
                  <li key={device.id}>
                    <details className="group/device">
                      <summary className="flex cursor-pointer list-none items-center gap-3 rounded-md px-3 py-2 outline-none hover:bg-muted/50 focus-visible:ring-3 focus-visible:ring-ring/50">
                        <span className="flex min-w-0 flex-1 items-center gap-2">
                          <span className="break-all font-medium">{device.name}</span>
                          {device.unlock === "passkey" && (
                            <span
                              role="img"
                              aria-label={t("remoteAdmin.requirePasskey")}
                              title={t("remoteAdmin.requirePasskey")}
                              className="shrink-0 text-primary"
                            >
                              <KeyRound aria-hidden="true" className="size-4" />
                            </span>
                          )}
                        </span>
                        <span className="text-xs text-muted-foreground">{lastSeen(device.id)}</span>
                        <ChevronRight
                          aria-hidden="true"
                          className="size-4 shrink-0 text-muted-foreground transition-transform group-open/device:rotate-90"
                        />
                      </summary>
                      <div className="flex flex-wrap items-end justify-between gap-3 px-3 pt-1 pb-3">
                        <div className="space-y-2">
                          <DeviceLockSettings
                            device={device}
                            disabled={disabled}
                            onUnlockChange={(method) => void access.setUnlock(device.id, method)}
                            onBackgroundLockChange={(seconds) => void access.setBackgroundLock(device.id, seconds)}
                          />
                        </div>
                        <ConfirmButton
                          label={t("remoteAdmin.revoke")}
                          title={t("remoteAdmin.confirm.revokeTitle", { name: device.name })}
                          description={t("remoteAdmin.confirm.revokeDevice")}
                          disabled={disabled}
                          onConfirm={() => void access.revokeDevice(device.id)}
                        />
                      </div>
                    </details>
                  </li>
                ))}
              </ul>
            )}
          </ActionSection>

          <ActionSection
            title={t("remoteAdmin.passkeys")}
            action={
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={disabled}
                onClick={() => void access.acceptPasskey()}
              >
                <Plus aria-hidden="true" />
                {t("relayAdmin.addPasskey")}
              </Button>
            }
          >
            <p className="[word-break:auto-phrase] text-muted-foreground">{t("remoteAdmin.passkeysDescription")}</p>
            {passkeySeconds > 0 && (
              <p className="rounded-md border border-primary/60 p-4">
                {t("remoteAdmin.passkeyRegistrationOpen", { seconds: passkeySeconds })}
              </p>
            )}
            {passkeys?.length === 0 && <p className="text-muted-foreground">{t("remoteAdmin.noPasskeys")}</p>}
            {passkeys && passkeys.length > 0 && (
              <ul className="divide-y rounded-md border">
                {passkeys.map((passkey) => (
                  <li key={passkey.id} className="flex items-center justify-between gap-3 px-3 py-2">
                    <div className="min-w-0">
                      <p className="break-all font-medium">{t("remoteAdmin.passkeyName", { name: passkey.name })}</p>
                      <p className="text-xs text-muted-foreground">
                        {t("remoteAdmin.passkeyDates", {
                          created: timeFormat.format(passkey.created_at * 1000),
                          used:
                            passkey.last_used_at === null
                              ? t("remoteAdmin.passkeyNeverUsed")
                              : timeFormat.format(passkey.last_used_at * 1000),
                        })}
                      </p>
                    </div>
                    <ConfirmButton
                      label={t("remoteAdmin.revoke")}
                      title={t("remoteAdmin.confirm.deletePasskeyTitle", { name: passkey.name })}
                      description={t("remoteAdmin.confirm.deletePasskey")}
                      disabled={disabled}
                      onConfirm={() => void access.deletePasskey(passkey.id)}
                    />
                  </li>
                ))}
              </ul>
            )}
          </ActionSection>
        </TabsContent>

        <TabsContent value="peers" className="p-2">
          <ActionSection
            title={t("relayAdmin.peers")}
            action={
              <div className="flex gap-2">
                {peers && peers.length > 0 && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={disabled}
                    onClick={() => void access.checkPeers()}
                  >
                    {t("remoteAdmin.checkPeers")}
                  </Button>
                )}
                <Button
                  type="button"
                  size="sm"
                  aria-expanded={addingPeer}
                  disabled={disabled}
                  onClick={() => setAddingPeer(!addingPeer)}
                >
                  <Plus aria-hidden="true" />
                  {t("relayAdmin.addPeer")}
                </Button>
              </div>
            }
          >
            {addingPeer && (
              <form
                className="space-y-3 rounded-md border border-primary/60 p-4"
                onSubmit={(event) => {
                  event.preventDefault();
                  void access.addPeer(peerOrigin, peerPin).then((added) => {
                    if (!added) return;
                    setPeerOrigin("");
                    setPeerPin("");
                    setAddingPeer(false);
                  });
                }}
              >
                <p>{t("relayAdmin.peersDescription")}</p>
                <div className="flex flex-wrap items-center gap-2">
                  <Input
                    id="relay-peer-origin"
                    type="url"
                    className="min-w-0 flex-1"
                    placeholder="https://other.tailnet.ts.net"
                    aria-label={t("remoteAdmin.peerOrigin")}
                    value={peerOrigin}
                    disabled={disabled}
                    onChange={(event) => setPeerOrigin(event.currentTarget.value)}
                  />
                  <Input
                    id="relay-peer-pin"
                    type="text"
                    inputMode="numeric"
                    maxLength={6}
                    autoComplete="off"
                    className="w-32"
                    placeholder={t("remoteAdmin.hubPin")}
                    aria-label={t("remoteAdmin.hubPin")}
                    value={peerPin}
                    disabled={disabled}
                    onChange={(event) => setPeerPin(event.currentTarget.value)}
                  />
                  <Button type="submit" disabled={disabled || !peerOrigin || !peerPin}>
                    {t("remoteAdmin.addPeer")}
                  </Button>
                </div>
              </form>
            )}
            {peers?.length === 0 && <p className="text-muted-foreground">{t("remoteAdmin.noPeers")}</p>}
            {peers && peers.length > 0 && (
              <ul className="divide-y rounded-md border">
                {peers.map((peer) => (
                  <li key={peer.id} className="flex items-center justify-between gap-3 px-3 py-2">
                    <div className="min-w-0">
                      <p className="break-all font-medium">{peer.name}</p>
                      <p className="break-all text-xs text-muted-foreground">{peer.origin}</p>
                      <p className={peer.status === "ok" ? "text-xs" : "text-xs text-destructive"}>
                        {t(peerStatusKey(peer.status))}
                      </p>
                    </div>
                    <ConfirmButton
                      label={t("remoteAdmin.revoke")}
                      title={t("remoteAdmin.confirm.revokeTitle", { name: peer.name })}
                      description={t("remoteAdmin.confirm.removePeer")}
                      disabled={disabled}
                      onConfirm={() => void access.removePeer(peer.id)}
                    />
                  </li>
                ))}
              </ul>
            )}
          </ActionSection>
        </TabsContent>

        <TabsContent value="admin" className="space-y-8 p-2">
          <ActionSection
            title={t("relayAdmin.admins")}
            action={
              <Button type="button" size="sm" disabled={disabled} onClick={() => void access.createPin("admin")}>
                <Plus aria-hidden="true" />
                {t("relayAdmin.addAdmin")}
              </Button>
            }
          >
            {pinSteps("admin")}
            {admins && admins.length > 0 && (
              <ul className="divide-y rounded-md border">
                {admins.map((admin) => (
                  <li key={admin.id} className="flex items-center justify-between gap-3 px-3 py-2">
                    <div className="min-w-0">
                      <p className="break-all font-medium">{admin.name}</p>
                      <p className="text-xs text-muted-foreground">{lastSeen(admin.id)}</p>
                    </div>
                    <ConfirmButton
                      label={t("remoteAdmin.revoke")}
                      title={t("remoteAdmin.confirm.revokeTitle", { name: admin.name })}
                      description={t("remoteAdmin.confirm.revokeAdmin", { name: admin.name })}
                      disabled={disabled}
                      onConfirm={() => void access.revokeDevice(admin.id)}
                    />
                  </li>
                ))}
              </ul>
            )}
          </ActionSection>
          <ActionSection
            title={t("relayAdmin.thisPc")}
            action={
              <ConfirmButton
                label={t("relayAdmin.forget")}
                title={t("relayAdmin.forgetConfirmation")}
                description={t("relayAdmin.forgetDescription")}
                disabled={forgetting}
                onConfirm={onForget}
              />
            }
          >
            <p className="text-muted-foreground">{t("relayAdmin.forgetDescription")}</p>
          </ActionSection>
        </TabsContent>

        <TabsContent value="log" className="p-2">
          <RemoteAuditLog relay />
        </TabsContent>
      </Tabs>
    </div>
  );
}
