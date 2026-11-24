import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, Monitor } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Brand } from "./brands";

export function BrandName({ brand, nameClassName }: { brand: Brand; nameClassName?: string }) {
  const { t } = useTranslation();
  return <span className="inline-flex min-w-0 items-center gap-2">
    {brand.kind === "local" && <span role="img" aria-label={t("brands.local")} title={t("brands.local")}>
      <Monitor aria-hidden="true" className="size-4 shrink-0" />
    </span>}
    <span className={`break-words ${nameClassName ?? ""}`}>{brand.name?.trim() || t("brands.unknownName")}</span>
  </span>;
}

export function BrandLink({ brand, disabled = false, label }: { brand: Brand; disabled?: boolean; label?: string }) {
  const { t } = useTranslation();
  const [error, setError] = useState(false);

  if (brand.kind !== "erogamescape") return null;

  async function openBrand() {
    setError(false);
    try {
      await openUrl(`https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/brand.php?brand=${encodeURIComponent(brand.id)}`);
    } catch (reason) {
      console.error("Failed to open ErogameScape brand page:", reason);
      setError(true);
    }
  }

  return <span className="inline-flex flex-wrap items-center gap-1">
    <button type="button" disabled={disabled} onClick={() => void openBrand()}
      aria-label={t("brands.openBrandPage", { name: brand.name?.trim() || t("brands.unknownName"), id: brand.id })}
      className={`inline-flex items-center gap-1 ${label ? "text-sm" : "text-xs"} text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50`}>
      {label ?? `ID: ${brand.id}`} <ExternalLink aria-hidden="true" className="size-3.5" />
    </button>
    {error && <span role="alert" className="text-xs text-destructive">{t("erogamescape.openGamePageError")}</span>}
  </span>;
}
