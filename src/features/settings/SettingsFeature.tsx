import { useState } from "react";
import { AppearanceSettings } from "./appearance/AppearanceSettings";
import { GeneralSettings } from "./general/GeneralSettings";
import { GameLaunchSettings } from "./launch/GameLaunchSettings";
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
] as const;

export type SettingsTab = (typeof settingsTabs)[number]["value"];

/** `settingsTab` is the tab to open with, rather than the first. */
export function SettingsFeature({ settingsTab }: { settingsTab?: SettingsTab }) {
  const { t } = useTranslation();
  const [initialTab] = useState(settingsTab ?? "general");

  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">{t("settings.title")}</h1>
      </header>
      <Tabs
        defaultValue={initialTab}
        className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4"
      >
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
