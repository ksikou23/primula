import { useState, type ReactNode } from "react";
import { ChevronRight, KeyRound, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { Tabs, TabsIndicator, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ConfirmButton } from "./ConfirmButton";
import { DeviceLockSettings } from "./DeviceLockSettings";
import { peerStatusKey, type Device, type DeviceKind, type useRemoteAccess } from "./useRemoteAccess";

// The parts that the screens of this PC's remote and of the relay it manages share.

type Access = ReturnType<typeof useRemoteAccess>;

/** A card whose `TabsContent` children are shown by tab, starting with the first. */
export function SectionTabs({
  tabs,
  children,
}: {
  tabs: readonly { value: string; title: string }[];
  children: ReactNode;
}) {
  return (
    <Tabs
      defaultValue={tabs[0].value}
      className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4 text-card-foreground"
    >
      <div className="space-y-2">
        <TabsList variant="line" className="relative w-fit">
          {tabs.map(({ value, title }) => (
            <TabsTrigger key={value} value={value} className="flex-none px-3">
              {title}
            </TabsTrigger>
          ))}
          <TabsIndicator />
        </TabsList>
        <Separator className="bg-foreground/30" />
      </div>
      {children}
    </Tabs>
  );
}

/** A titled section, with its main button beside the title. */
export function ActionSection({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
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

/** Explanations that only some people need, closed until asked for. */
export function Disclosure({ summary, children }: { summary: string; children: ReactNode }) {
  return (
    <details className="group/disclosure text-sm">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1 rounded-md text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50">
        <ChevronRight
          aria-hidden="true"
          className="size-4 shrink-0 transition-transform group-open/disclosure:rotate-90"
        />
        {summary}
      </summary>
      <div className="space-y-2 pt-2">{children}</div>
    </details>
  );
}

const pinTexts = {
  device: { steps: "relayAdmin.pairingSteps", label: "remoteAdmin.pin" },
  hub: { steps: "remoteAdmin.hubPinSteps", label: "remoteAdmin.hubPin" },
  admin: { steps: "relayAdmin.adminSteps", label: "relayAdmin.adminPin" },
} as const;

/** The PIN just issued for a device of this kind, with what to do with it. */
export function PinSteps({ access, kind, origin }: { access: Access; kind: DeviceKind; origin: string }) {
  const { t } = useTranslation();
  const { pin } = access;
  if (pin?.kind !== kind) return null;
  return (
    <div className="space-y-2 rounded-md border border-primary/60 p-4">
      <p>{t(pinTexts[kind].steps)}</p>
      <p className="break-all font-mono">{origin}</p>
      {/* No space after the PIN: double-clicking the PIN on Windows would select it too. */}
      <p>
        {t(pinTexts[kind].label)}: <strong className="mr-1 text-xl tabular-nums">{pin.value}</strong>(
        {t("remoteAdmin.expires", { seconds: pin.seconds })})
      </p>
    </div>
  );
}

function useTimeFormat() {
  const { i18n } = useTranslation();
  return new Intl.DateTimeFormat(i18n.resolvedLanguage ?? i18n.language, { dateStyle: "medium", timeStyle: "short" });
}

function LastSeen({ access, id }: { access: Access; id: string }) {
  const { t } = useTranslation();
  const timeFormat = useTimeFormat();
  const time = access.lastConnected[id];
  return (
    <span className="text-xs text-muted-foreground">
      {time === undefined
        ? t("remoteAdmin.lastSeenUnknown")
        : t("remoteAdmin.lastSeen", { time: timeFormat.format(time * 1000) })}
    </span>
  );
}

/** The PCs registered as hubs or admins, which have no settings of their own. */
export function RegisteredPcs({
  access,
  pcs,
  disabled,
  confirmation,
}: {
  access: Access;
  pcs: Device[];
  disabled: boolean;
  confirmation: "remoteAdmin.confirm.revokeHub" | "remoteAdmin.confirm.revokeAdmin";
}) {
  const { t } = useTranslation();
  if (pcs.length === 0) return null;
  return (
    <ul className="divide-y rounded-md border">
      {pcs.map((pc) => (
        <li key={pc.id} className="flex items-center justify-between gap-3 px-3 py-2">
          <div className="min-w-0">
            <p className="break-all font-medium">{pc.name}</p>
            <LastSeen access={access} id={pc.id} />
          </div>
          <ConfirmButton
            label={t("remoteAdmin.revoke")}
            title={t("remoteAdmin.confirm.revokeTitle", { name: pc.name })}
            description={t(confirmation, { name: pc.name })}
            disabled={disabled}
            onConfirm={() => void access.revokeDevice(pc.id)}
          />
        </li>
      ))}
    </ul>
  );
}

/** The devices that people use the remote from, and the passkeys that confirm who uses them. */
export function DeviceSections({ access, disabled, origin }: { access: Access; disabled: boolean; origin: string }) {
  const { t } = useTranslation();
  const timeFormat = useTimeFormat();
  const { passkeys, passkeySeconds } = access;
  const devices = access.devices?.filter((device) => device.kind === "device");

  return (
    <>
      <ActionSection
        title={t("remoteAdmin.devices")}
        action={
          <Button type="button" size="sm" disabled={disabled} onClick={() => void access.createPin("device")}>
            <Plus aria-hidden="true" />
            {t("relayAdmin.addDevice")}
          </Button>
        }
      >
        <PinSteps access={access} kind="device" origin={origin} />
        {devices?.length === 0 && <p className="text-muted-foreground">{t("remoteAdmin.noDevices")}</p>}
        {devices && devices.length > 0 && (
          <ul className="divide-y rounded-md border">
            {devices.map((device) => (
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
                    <LastSeen access={access} id={device.id} />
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
    </>
  );
}

/** The other PCs whose games are in the list, and a form that registers one. */
export function PeerSection({
  access,
  disabled,
  title,
  description,
  empty,
  children,
}: {
  access: Access;
  disabled: boolean;
  title: string;
  /** How to register a PC. */
  description: string;
  /** Shown while no PC is registered. */
  empty: string;
  /** What registering PCs does, shown above them. */
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  const { peers } = access;
  const [adding, setAdding] = useState(false);
  const [origin, setOrigin] = useState("");
  const [pin, setPin] = useState("");

  return (
    <ActionSection
      title={title}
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
          <Button type="button" size="sm" aria-expanded={adding} disabled={disabled} onClick={() => setAdding(!adding)}>
            <Plus aria-hidden="true" />
            {t("relayAdmin.addPeer")}
          </Button>
        </div>
      }
    >
      {children}
      {adding && (
        <form
          className="space-y-3 rounded-md border border-primary/60 p-4"
          onSubmit={(event) => {
            event.preventDefault();
            void access.addPeer(origin, pin).then((added) => {
              if (!added) return;
              setOrigin("");
              setPin("");
              setAdding(false);
            });
          }}
        >
          <p>{description}</p>
          <div className="flex flex-wrap items-center gap-2">
            <Input
              id="peer-origin"
              type="url"
              className="min-w-0 flex-1"
              placeholder="https://other.tailnet.ts.net"
              aria-label={t("remoteAdmin.peerOrigin")}
              value={origin}
              disabled={disabled}
              onChange={(event) => setOrigin(event.currentTarget.value)}
            />
            <Input
              id="peer-pin"
              type="text"
              inputMode="numeric"
              maxLength={6}
              autoComplete="off"
              className="w-32"
              placeholder={t("remoteAdmin.hubPin")}
              aria-label={t("remoteAdmin.hubPin")}
              value={pin}
              disabled={disabled}
              onChange={(event) => setPin(event.currentTarget.value)}
            />
            <Button type="submit" disabled={disabled || !origin || !pin}>
              {t("remoteAdmin.addPeer")}
            </Button>
          </div>
        </form>
      )}
      {peers?.length === 0 && <p className="text-muted-foreground">{empty}</p>}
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
  );
}
