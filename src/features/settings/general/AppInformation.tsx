import packageJson from "../../../../package.json";
import { useTranslation } from "react-i18next";
import { LicenseInformation } from "./LicenseInformation";
import { SettingsFolderButton } from "./SettingsFolderButton";

export function AppInformation() {
  const { t } = useTranslation();
  return (
    <section className="rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">
        {t("settings.general.appInformation")}
      </h2>
      <div className="mt-4 flex items-center justify-between">
        <span className="text-sm font-medium">
          {t("settings.general.version")}
        </span>
        <span className="text-sm text-muted-foreground">
          {packageJson.version}
        </span>
      </div>
      <div className="mt-4">
        <SettingsFolderButton />
      </div>
      <div className="mt-4 border-t border-border pt-4">
        <LicenseInformation />
      </div>
    </section>
  );
}
