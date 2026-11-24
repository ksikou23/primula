import { CalendarDays, Gamepad2, Home, Settings2, Tags } from "lucide-react";
import { HomeFeature } from "./home/HomeFeature";
import { GamesFeature } from "./games/GamesFeature";
import { SettingsFeature } from "./settings/SettingsFeature";
import { DailyReviewFeature } from "./playtime/DailyReviewFeature";
import { BrandsFeature } from "./brands/BrandsFeature";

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
    id: "brands",
    labelKey: "navigation.brands",
    icon: Tags,
    component: BrandsFeature,
  },
  {
    id: "review",
    labelKey: "navigation.review",
    icon: CalendarDays,
    component: DailyReviewFeature,
  },
  {
    id: "settings",
    labelKey: "navigation.settings",
    icon: Settings2,
    component: SettingsFeature,
  },
] as const;

export type FeatureId = (typeof featureRegistry)[number]["id"];
