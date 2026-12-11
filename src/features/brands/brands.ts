/** A VNDB brand is only ever the automatic brand of a game, never chosen by hand. */
export type BrandSelection = { kind: "auto" } | { kind: "local" | "erogamescape" | "vndb"; id: string };

export type Brand = {
  kind: "local" | "erogamescape" | "vndb";
  id: string;
  name: string | null;
  /** The name for people who may not read Japanese, when it differs from the name. */
  romanizedName?: string | null;
  furigana: string | null;
};

export type BrandSnapshot = {
  brands: Brand[];
  games: {
    gameId: string;
    selection: BrandSelection;
    effective: BrandSelection | null;
    /** The brand for people who may not read Japanese, when it differs from the effective one. */
    romanizedEffective?: BrandSelection | null;
  }[];
};

export type InitialGameBrand =
  { status: "assigned"; brand: Brand } | { status: "unassigned" } | { status: "not_found" };

export function brandKey(brand: Brand | BrandSelection): string {
  return brand.kind === "auto" ? "auto" : `${brand.kind}:${brand.id}`;
}

export function gameBrandFromSnapshot(snapshot: BrandSnapshot, gameId: string): InitialGameBrand | undefined {
  const game = snapshot.games.find((item) => item.gameId === gameId);
  if (!game) return undefined;
  if (!game.effective) return { status: "unassigned" };
  const key = brandKey(game.effective);
  const brand = snapshot.brands.find((item) => brandKey(item) === key);
  return brand ? { status: "assigned", brand } : { status: "not_found" };
}

export function sortBrands(brands: Brand[], locale: string, unknown: string): Brand[] {
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: "accent" });
  return [...brands].sort(
    (a, b) =>
      collator.compare(a.furigana?.trim() || a.name || unknown, b.furigana?.trim() || b.name || unknown) ||
      collator.compare(a.name || unknown, b.name || unknown) ||
      brandKey(a).localeCompare(brandKey(b)),
  );
}
