import { type ReactNode } from "react";
import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { TabsContent } from "@/components/ui/tabs";
import { HubDiagram } from "./HubDiagram";
import { PeerGameOpenerSettings } from "./PeerGameOpenerSettings";
import { RemoteAuditLog } from "./RemoteAuditLog";
import { ActionSection, DeviceSections, PeerSection, PinSteps, RegisteredPcs, SectionTabs } from "./RemoteSections";
import { RemoteNotes } from "./RemoteSetup";
import { ServeCommand } from "./ServeCommand";
import { remoteErrorKey } from "./remoteError";
import { useRemoteAccess } from "./useRemoteAccess";

/** This PC's running remote: its devices, other PCs, settings and log, each in a tab. */
export function RunningRemote({
  origin,
  port,
  hubOnly,
  children,
}: {
  origin: string;
  port: number;
  /** Whether this PC is set to be only a hub, so that it has no games for another hub to list. */
  hubOnly: boolean;
  /** The settings that can be changed whether or not the remote is running. */
  children: ReactNode;
}) {
  const { t } = useTranslation();
  // Held above the tabs, so that a PIN is still shown after looking at another tab.
  const access = useRemoteAccess(false);
  const { devices, busy, error } = access;
  const errorKey = remoteErrorKey(error);
  const hubs = devices?.filter((device) => device.kind === "hub");

  return (
    <>
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("remoteAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
      <SectionTabs
        tabs={[
          { value: "devices", title: t("relayAdmin.tabs.devices") },
          { value: "peers", title: t("remoteAdmin.tabs.peers") },
          { value: "settings", title: t("remoteAdmin.tabs.settings") },
          { value: "log", title: t("remoteAdmin.auditLog.title") },
        ]}
      >
        <TabsContent value="devices" className="space-y-8 p-2">
          <DeviceSections access={access} disabled={busy} origin={origin} />
        </TabsContent>

        {/* Kept, so that an address entered here is still there after looking at another tab. */}
        <TabsContent value="peers" className="space-y-8 p-2" keepMounted>
          <PeerSection
            access={access}
            disabled={busy}
            title={t("remoteAdmin.ownHub")}
            description={t("remoteAdmin.peersDescription")}
            empty={t("remoteAdmin.noPeers")}
          >
            <p className="text-muted-foreground">{t("remoteAdmin.ownHubDescription")}</p>
            <HubDiagram kind="ownHub" />
          </PeerSection>
          <PeerGameOpenerSettings />
          {/* A hub registered before this PC became only a hub can still be removed. */}
          {(!hubOnly || (hubs && hubs.length > 0)) && (
            <ActionSection
              title={t("remoteAdmin.hubs")}
              action={
                !hubOnly && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={busy}
                    onClick={() => void access.createPin("hub")}
                  >
                    <Plus aria-hidden="true" />
                    {t("remoteAdmin.createHubPin")}
                  </Button>
                )
              }
            >
              {!hubOnly && (
                <>
                  <p className="text-muted-foreground">{t("remoteAdmin.hubsDescription")}</p>
                  <HubDiagram kind="otherHub" />
                </>
              )}
              <PinSteps access={access} kind="hub" origin={origin} />
              {hubs?.length === 0 && <p className="text-muted-foreground">{t("remoteAdmin.noHubs")}</p>}
              <RegisteredPcs
                access={access}
                pcs={hubs ?? []}
                disabled={busy}
                confirmation="remoteAdmin.confirm.revokeHub"
              />
            </ActionSection>
          )}
        </TabsContent>

        {/* Kept, so that its settings are already loaded when it is opened. */}
        <TabsContent value="settings" className="space-y-8 p-2" keepMounted>
          {children}
          <ActionSection title={t("remoteAdmin.connectionSettings")}>
            <p className="text-muted-foreground">{t("remoteAdmin.changeWhileStopped")}</p>
            <div>
              <p className="break-all">
                {t("remoteAdmin.origin")}: {origin}
              </p>
              <p>
                {t("remoteAdmin.localPort")}: 127.0.0.1:{port}
              </p>
            </div>
            <h3 className="font-medium">{t("remoteAdmin.serveCommand")}</h3>
            <ServeCommand origin={origin} port={port} />
          </ActionSection>
          <RemoteNotes hubOnly={hubOnly} />
        </TabsContent>

        <TabsContent value="log" className="p-2">
          <RemoteAuditLog relay={false} />
        </TabsContent>
      </SectionTabs>
    </>
  );
}
