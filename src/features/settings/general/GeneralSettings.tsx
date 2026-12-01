import { AppInformation } from "./AppInformation";
import { LanguageSettings } from "./LanguageSettings";
import { TrayAndStartupSettings } from "./TrayAndStartupSettings";
import { PlaytimeSettings } from "./PlaytimeSettings";
import { ErogamescapeSettings } from "./ErogamescapeSettings";
import { ExternalInformationUpdate } from "./ExternalInformationUpdate";
import { ThumbnailSettings } from "./ThumbnailSettings";

export function GeneralSettings() {
  return (
    <div className="space-y-4">
      <LanguageSettings />
      <TrayAndStartupSettings />
      <PlaytimeSettings />
      <ErogamescapeSettings />
      <ExternalInformationUpdate />
      <ThumbnailSettings />
      <AppInformation />
    </div>
  );
}
