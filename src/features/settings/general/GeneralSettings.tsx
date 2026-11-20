import { AppInformation } from "./AppInformation";
import { LanguageSettings } from "./LanguageSettings";
import { TraySettings } from "./TraySettings";

export function GeneralSettings() {
  return (
    <div className="space-y-4">
      <LanguageSettings />
      <TraySettings />
      <AppInformation />
    </div>
  );
}
