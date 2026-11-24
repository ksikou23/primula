import { Monitor } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Brand } from "./brands";

export function BrandName({ brand }: { brand: Brand }) {
  const { t } = useTranslation();
  return <span className="inline-flex min-w-0 items-center gap-2">
    {brand.kind === "local" && <span role="img" aria-label={t("brands.local")} title={t("brands.local")}>
      <Monitor aria-hidden="true" className="size-4 shrink-0" />
    </span>}
    <span className="break-words">{brand.name?.trim() || t("brands.unknownName")}</span>
    {brand.kind === "erogamescape" && <span className="text-xs text-muted-foreground">ID: {brand.id}</span>}
  </span>;
}
