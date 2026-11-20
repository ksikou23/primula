import { Gamepad2, Home, Settings2 } from "lucide-react";
import { HomeFeature } from "./home/HomeFeature";
import { GamesFeature } from "./games/GamesFeature";
import { SettingsFeature } from "./settings/SettingsFeature";

export const featureRegistry = [
  {
    id: "home",
    labelKey: "navigation.home",
    icon: Home,
    component: HomeFeature,
  },
  {
    id: "games",
    labelKey: "navigation.games",
    icon: Gamepad2,
    component: GamesFeature,
  },
  {
    id: "settings",
    labelKey: "navigation.settings",
    icon: Settings2,
    component: SettingsFeature,
  },
] as const;

export type FeatureId = (typeof featureRegistry)[number]["id"];
