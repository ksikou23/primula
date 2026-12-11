import { useTranslation } from "react-i18next";
import { RelaySettings } from "./RelaySettings";

export function RelayFeature() {
  const { t } = useTranslation();

  return (
    <section className="mx-auto w-full max-w-3xl space-y-8">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">{t("relayAdmin.title")}</h1>
      </header>
      <RelaySettings />
    </section>
  );
}
