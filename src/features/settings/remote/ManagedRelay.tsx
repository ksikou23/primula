import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { TabsContent } from "@/components/ui/tabs";
import { ConfirmButton } from "./ConfirmButton";
import { RemoteAuditLog } from "./RemoteAuditLog";
import { ActionSection, DeviceSections, PeerSection, PinSteps, RegisteredPcs, SectionTabs } from "./RemoteSections";
import { remoteErrorKey } from "./remoteError";
import { useRemoteAccess } from "./useRemoteAccess";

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
  const { t } = useTranslation();
  // Held above the tabs, so that a PIN is still shown after looking at another tab.
  const access = useRemoteAccess(true);
  const { devices, error } = access;
  // `null` when the relay is too old to tell its version.
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const errorKey = remoteErrorKey(error);
  const connected = devices !== null;
  const disabled = access.busy || forgetting || !connected;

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
      <SectionTabs
        tabs={[
          { value: "devices", title: t("relayAdmin.tabs.devices") },
          { value: "peers", title: t("relayAdmin.tabs.peers") },
          { value: "admin", title: t("relayAdmin.tabs.admin") },
          { value: "log", title: t("remoteAdmin.auditLog.title") },
        ]}
      >
        <TabsContent value="devices" className="space-y-8 p-2">
          <DeviceSections access={access} disabled={disabled} origin={origin} />
        </TabsContent>

        {/* Kept, so that an address entered here is still there after looking at another tab. */}
        <TabsContent value="peers" className="p-2" keepMounted>
          <PeerSection
            access={access}
            disabled={disabled}
            title={t("relayAdmin.peers")}
            description={t("relayAdmin.peersDescription")}
            empty={t("relayAdmin.noPeers")}
          />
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
            <PinSteps access={access} kind="admin" origin={origin} />
            <RegisteredPcs
              access={access}
              pcs={devices?.filter((device) => device.kind === "admin") ?? []}
              disabled={disabled}
              confirmation="remoteAdmin.confirm.revokeAdmin"
            />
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
      </SectionTabs>
    </div>
  );
}
