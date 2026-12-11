import { useTranslation } from "react-i18next";
import { RemoteSettings } from "./RemoteSettings";

export function RemoteFeature() {
  const { t } = useTranslation();

  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">{t("remoteAdmin.title")}</h1>
      </header>
      <RemoteSettings />
    </section>
  );
}
