import { AppInformation } from "./AppInformation";
import { LanguageSettings } from "./LanguageSettings";
import { TraySettings } from "./TraySettings";
import { PlaytimeSettings } from "./PlaytimeSettings";
import { ErogamescapeSettings } from "./ErogamescapeSettings";
import { ThumbnailSettings } from "./ThumbnailSettings";

export function GeneralSettings() {
  return (
    <div className="space-y-4">
      <LanguageSettings />
      <TraySettings />
      <PlaytimeSettings />
      <ErogamescapeSettings />
      <ThumbnailSettings />
      <AppInformation />
    </div>
  );
}
