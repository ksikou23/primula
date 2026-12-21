import {
  Archive,
  CalendarDays,
  Gamepad2,
  Home,
  Images,
  MonitorSmartphone,
  Server,
  Settings2,
  Tags,
} from "lucide-react";
import { HomeFeature } from "./home/HomeFeature";
import { GamesFeature } from "./games/GamesFeature";
import { SettingsFeature } from "./settings/SettingsFeature";
import { RelayFeature } from "./settings/remote/RelayFeature";
import { RemoteFeature } from "./settings/remote/RemoteFeature";
import { DailyReviewFeature } from "./playtime/DailyReviewFeature";
import { BrandsFeature } from "./brands/BrandsFeature";
import { ArchiveFeature } from "./archive/ArchiveFeature";
import { ScreenshotsFeature } from "./screenshots/ScreenshotsFeature";

/** The screens of the side menu. `bottom` puts an item at the bottom of the menu, apart from the others. */
export const featureRegistry = [
  {
    id: "home",
    labelKey: "navigation.home",
    icon: Home,
    component: HomeFeature,
    bottom: false,
  },
  {
    id: "games",
    labelKey: "navigation.games",
    icon: Gamepad2,
    component: GamesFeature,
    bottom: false,
  },
  {
    id: "brands",
    labelKey: "navigation.brands",
    icon: Tags,
    component: BrandsFeature,
    bottom: false,
  },
  {
    id: "review",
    labelKey: "navigation.review",
    icon: CalendarDays,
    component: DailyReviewFeature,
    bottom: false,
  },
  {
    id: "screenshots",
    labelKey: "navigation.screenshots",
    icon: Images,
    component: ScreenshotsFeature,
    bottom: false,
  },
  {
    id: "archive",
    labelKey: "navigation.archive",
    icon: Archive,
    component: ArchiveFeature,
    bottom: false,
  },
  {
    id: "remote",
    labelKey: "remoteAdmin.title",
    icon: MonitorSmartphone,
    component: RemoteFeature,
    bottom: true,
  },
  {
    id: "relay",
    labelKey: "relayAdmin.title",
    icon: Server,
    component: RelayFeature,
    bottom: true,
  },
  {
    id: "settings",
    labelKey: "navigation.settings",
    icon: Settings2,
    component: SettingsFeature,
    bottom: true,
  },
] as const;

export type FeatureId = (typeof featureRegistry)[number]["id"];
