import { AppInformation } from "./AppInformation";
import { LanguageSettings } from "./LanguageSettings";

export function GeneralSettings() {
  return (
    <div className="space-y-4">
      <LanguageSettings />
      <AppInformation />
    </div>
  );
}
