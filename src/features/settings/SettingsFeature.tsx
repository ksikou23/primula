import { AppearanceSettings } from "./appearance/AppearanceSettings";
import { GeneralSettings } from "./general/GeneralSettings";
import {
  Tabs,
  TabsIndicator,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@/components/ui/tabs";
import { Separator } from "@/components/ui/separator";
import { useTranslation } from "react-i18next";

export function SettingsFeature() {
  const { t } = useTranslation();

  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">
          {t("settings.title")}
        </h1>
      </header>
      <Tabs
        defaultValue="general"
        className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4"
      >
        <div className="space-y-2">
          <TabsList variant="line" className="relative w-fit">
            <TabsTrigger value="general" className="flex-none px-3">
              {t("settings.general.title")}
            </TabsTrigger>
            <TabsTrigger value="appearance" className="flex-none px-3">
              {t("settings.appearance.title")}
            </TabsTrigger>
            <TabsIndicator />
          </TabsList>
          <Separator className="bg-foreground/30" />
        </div>
        <TabsContent value="general">
          <GeneralSettings />
        </TabsContent>
        <TabsContent value="appearance">
          <AppearanceSettings />
        </TabsContent>
      </Tabs>
    </section>
  );
}
