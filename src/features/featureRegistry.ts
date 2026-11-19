import { MessageCircle, Settings2 } from "lucide-react";
import { GreetingFeature } from "./greeting/GreetingFeature";
import { SettingsFeature } from "./settings/SettingsFeature";

export const featureRegistry = [
  {
    id: "greeting",
    label: "Greeting",
    icon: MessageCircle,
    component: GreetingFeature,
  },
  {
    id: "settings",
    label: "Settings",
    icon: Settings2,
    component: SettingsFeature,
  },
] as const;

export type FeatureId = (typeof featureRegistry)[number]["id"];
