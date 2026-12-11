import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, Monitor } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Brand } from "./brands";

export function BrandName({ brand, nameClassName }: { brand: Brand; nameClassName?: string }) {
  const { t } = useTranslation();
  return (
    <span className="inline-flex min-w-0 items-center gap-2">
      {brand.kind === "local" && (
        <span role="img" aria-label={t("brands.local")} title={t("brands.local")}>
          <Monitor aria-hidden="true" className="size-4 shrink-0" />
        </span>
      )}
      <span className={`break-words ${nameClassName ?? ""}`}>{brand.name?.trim() || t("brands.unknownName")}</span>
    </span>
  );
}

export function BrandLink({
  brand,
  disabled = false,
  label,
  compact = false,
}: {
  brand: Brand;
  disabled?: boolean;
  label?: string;
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const [error, setError] = useState(false);

  if (brand.kind !== "erogamescape") return null;

  async function openBrand() {
    setError(false);
    try {
      await openUrl(`https://erogamescape.org/~ap2/ero/toukei_kaiseki/brand.php?brand=${encodeURIComponent(brand.id)}`);
    } catch (reason) {
      console.error("Failed to open ErogameScape brand page:", reason);
      setError(true);
    }
  }

  return (
    <span className="inline-flex flex-wrap items-center gap-1">
      <button
        type="button"
        disabled={disabled}
        onClick={() => void openBrand()}
        aria-label={t("brands.openBrandPage", { name: brand.name?.trim() || t("brands.unknownName") })}
        className={`inline-flex items-center text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50 ${label ? "gap-1 text-sm" : compact ? "size-5 justify-center rounded-md" : "size-8 justify-center rounded-md"}`}
      >
        {label && <>{label} </>}{" "}
        <ExternalLink aria-hidden="true" className={`${compact ? "size-3" : "size-4"} shrink-0`} />
      </button>
      {error && (
        <span role="alert" className="text-xs text-destructive">
          {t("erogamescape.openGamePageError", { site: "ErogameScape" })}
        </span>
      )}
    </span>
  );
}
