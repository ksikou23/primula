import { AppInformation } from "./AppInformation";
import { LanguageSettings } from "./LanguageSettings";
import { TraySettings } from "./TraySettings";
import { PlaytimeSettings } from "./PlaytimeSettings";
import { ErogamescapeSettings } from "./ErogamescapeSettings";

export function GeneralSettings() {
  return (
    <div className="space-y-4">
      <LanguageSettings />
      <TraySettings />
      <PlaytimeSettings />
      <ErogamescapeSettings />
      <AppInformation />
    </div>
  );
}
