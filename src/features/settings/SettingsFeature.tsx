import { AppearanceSettings } from "./appearance/AppearanceSettings";
import { GeneralSettings } from "./general/GeneralSettings";
import { GameLaunchSettings } from "./launch/GameLaunchSettings";
import { RemoteAudioSettings } from "./remote/RemoteAudioSettings";
import { RemoteAuditLog } from "./remote/RemoteAuditLog";
import { RelaySettings } from "./remote/RelaySettings";
import { RemoteSettings } from "./remote/RemoteSettings";
import { Tabs, TabsIndicator, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Separator } from "@/components/ui/separator";
import { useTranslation } from "react-i18next";

const settingsTabs = [
  {
    value: "general",
    titleKey: "settings.general.title",
    Component: GeneralSettings,
  },
  {
    value: "appearance",
    titleKey: "settings.appearance.title",
    Component: AppearanceSettings,
  },
  {
    value: "gameLaunch",
    titleKey: "settings.launch.title",
    Component: GameLaunchSettings,
  },
  {
    value: "remote",
    titleKey: "remoteAdmin.title",
    Component: RemoteSettingsPage,
  },
  {
    value: "relay",
    titleKey: "relayAdmin.title",
    Component: RelaySettings,
  },
] as const;

function RemoteSettingsPage() {
  return (
    <div className="space-y-4">
      <RemoteSettings />
      <RemoteAudioSettings />
      <RemoteAuditLog relay={false} />
    </div>
  );
}

export function SettingsFeature() {
  const { t } = useTranslation();

  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">{t("settings.title")}</h1>
      </header>
      <Tabs defaultValue="general" className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4">
        <div className="space-y-2">
          <TabsList variant="line" className="relative w-fit">
            {settingsTabs.map(({ value, titleKey }) => (
              <TabsTrigger key={value} value={value} className="flex-none px-3">
                {t(titleKey)}
              </TabsTrigger>
            ))}
            <TabsIndicator />
          </TabsList>
          <Separator className="bg-foreground/30" />
        </div>
        {settingsTabs.map(({ value, Component }) => (
          <TabsContent key={value} value={value}>
            <Component />
          </TabsContent>
        ))}
      </Tabs>
    </section>
  );
}
