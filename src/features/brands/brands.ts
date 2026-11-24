export type BrandSelection =
  | { kind: "auto" }
  | { kind: "local" | "erogamescape"; id: string };

export type Brand = {
  kind: "local" | "erogamescape";
  id: string;
  name: string | null;
  furigana: string | null;
};

export type BrandSnapshot = {
  brands: Brand[];
  games: { gameId: string; selection: BrandSelection; effective: BrandSelection | null }[];
};

export function brandKey(brand: Brand | BrandSelection): string {
  return brand.kind === "auto" ? "auto" : `${brand.kind}:${brand.id}`;
}

export function sortBrands(brands: Brand[], locale: string, unknown: string): Brand[] {
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: "accent" });
  return [...brands].sort((a, b) =>
    collator.compare(a.furigana?.trim() || a.name || unknown, b.furigana?.trim() || b.name || unknown)
    || collator.compare(a.name || unknown, b.name || unknown)
    || brandKey(a).localeCompare(brandKey(b)),
  );
}
