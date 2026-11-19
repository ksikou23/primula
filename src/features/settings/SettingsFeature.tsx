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

export function SettingsFeature() {
  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">Settings</h1>
      </header>
      <Tabs
        defaultValue="general"
        className="settings-tabs gap-4 rounded-xl border border-foreground/30 bg-card p-4"
      >
        <div className="space-y-2">
          <TabsList variant="line" className="relative w-fit">
            <TabsTrigger value="general" className="flex-none px-3">
              General
            </TabsTrigger>
            <TabsTrigger value="appearance" className="flex-none px-3">
              Appearance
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
