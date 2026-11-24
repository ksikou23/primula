import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { ArrowLeft, Pencil, Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { GameDetails, InitialGameDetails } from "../games/GameDetailFeature";
import { GamesFeature } from "../games/GamesFeature";
import { useGameTitlesChanged } from "../games/useGameTitlesChanged";
import { setVisibleThumbnailTargets } from "../games/useThumbnailCache";
import { useErogamescapeUpdate } from "../settings/general/erogamescapeUpdate";
import { BrandLink, BrandName } from "./BrandName";
import { brandKey, gameBrandFromSnapshot, sortBrands, type Brand, type BrandSnapshot } from "./brands";

type Game = GameDetails & { gameId: string };
type Data = { brands: BrandSnapshot; games: Game[] };

export function BrandsFeature({ onOpenGame, selectedBrand, onSelectBrand }: {
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
  selectedBrand: string | null;
  onSelectBrand: (key: string | null) => void;
}) {
  const { t, i18n } = useTranslation();
  const titles = useGameTitlesChanged();
  const { update } = useErogamescapeUpdate();
  const [data, setData] = useState<Data | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [retry, setRetry] = useState(0);
  const [editing, setEditing] = useState<Brand | "new" | null>(null);
  const [name, setName] = useState("");
  const [furigana, setFurigana] = useState("");
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Brand | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  useEffect(() => {
    if (!titles.initialized) return;
    let active = true;
    Promise.all([invoke<BrandSnapshot>("get_brands"), invoke<Game[]>("list_games")])
      .then(([brands, games]) => { if (active) { setData({ brands, games }); setLoadError(false); } })
      .catch((error: unknown) => {
        console.error("Failed to load brands:", error);
        if (active) { setData(null); setLoadError(true); }
      });
    return () => { active = false; };
  }, [titles.initialized, titles.revision, retry, update.generation, update.status]);

  const grouped = useMemo(() => {
    const groups = new Map<string, Game[]>();
    if (!data) return groups;
    const assignments = new Map(data.brands.games.map((item) => [item.gameId, item]));
    for (const game of data.games) {
      const item = assignments.get(game.gameId);
      if (!item) continue;
      const key = item.effective ? brandKey(item.effective) : "unassigned";
      const games = groups.get(key) ?? [];
      games.push(game);
      groups.set(key, games);
    }
    return groups;
  }, [data]);
  const brands = sortBrands(data?.brands.brands ?? [], i18n.resolvedLanguage ?? i18n.language, t("brands.unknownName"))
    .filter((brand) => brand.kind === "local" || (grouped.get(brandKey(brand))?.length ?? 0) > 0);
  const current = data?.brands.brands.find((brand) => brandKey(brand) === selectedBrand);
  const selectedGameIds = useMemo(() => new Set(
    (grouped.get(selectedBrand ?? "") ?? []).map((game) => game.gameId),
  ), [grouped, selectedBrand]);

  useEffect(() => {
    if (selectedBrand !== null && (!data || (selectedBrand !== "unassigned" && !current))) {
      setVisibleThumbnailTargets([]);
    }
  }, [current, data, selectedBrand]);

  function edit(brand: Brand | "new") {
    setEditing(brand);
    setName(brand === "new" ? "" : brand.name ?? "");
    setFurigana(brand === "new" ? "" : brand.furigana ?? "");
    setSaveError(null);
  }

  async function save() {
    if (!editing || saving) return;
    setSaving(true);
    setSaveError(null);
    try {
      await invoke("save_local_brand", { id: editing === "new" ? null : editing.id, name, furigana });
      setEditing(null);
      setRetry((value) => value + 1);
    } catch (error) {
      console.error("Failed to save local brand:", error);
      setSaveError(error === "duplicate_name" ? "brands.duplicateName" : error === "invalid_name" ? "brands.invalidName" : "brands.saveError");
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!deleting || saving) return;
    setSaving(true);
    setDeleteError(null);
    try {
      await invoke("delete_local_brand", { id: deleting.id });
      if (selectedBrand === brandKey(deleting)) onSelectBrand(null);
      setDeleting(null);
      setRetry((value) => value + 1);
    } catch (error) {
      console.error("Failed to delete local brand:", error);
      setDeleteError(error === "brand_in_use" ? "brands.inUse" : "brands.deleteError");
    } finally {
      setSaving(false);
    }
  }

  return <section className={`mx-auto w-full space-y-6 ${selectedBrand === null ? "max-w-3xl" : "max-w-[1856px]"}`}>
    <h1 className="text-2xl font-semibold tracking-tight">{t("brands.title")}</h1>
    {loadError ? <div role="alert" className="space-y-2 text-sm text-destructive">
      <p>{t("brands.loadError")}</p><Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>
    </div> : !data ? <p role="status" className="text-sm text-muted-foreground">{t("brands.loading")}</p> : selectedBrand !== null ? <>
      <Button type="button" variant="outline" size="sm" onClick={() => onSelectBrand(null)}><ArrowLeft aria-hidden="true" />{t("brands.back")}</Button>
      {selectedBrand === "unassigned" ? <h2 className="text-xl font-semibold">{t("brands.unassigned")}</h2>
        : current ? <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-xl font-semibold"><BrandName brand={current} /></h2>
          <BrandLink key={brandKey(current)} brand={current} />
        </div>
        : <p role="alert" className="text-sm text-destructive">{t("brands.notFound")}</p>}
      {(selectedBrand === "unassigned" || current) && <GamesFeature onOpenGame={(gameId, initialGame) => onOpenGame(gameId,
        initialGame && { ...initialGame, initialBrand: gameBrandFromSnapshot(data.brands, gameId) })} gameIds={selectedGameIds} />}
    </> : <>
      <Button type="button" onClick={() => edit("new")}><Plus aria-hidden="true" />{t("brands.add")}</Button>
      {brands.length === 0 && (grouped.get("unassigned")?.length ?? 0) === 0 && <p className="text-sm text-muted-foreground">{t("brands.empty")}</p>}
      <ul className="space-y-2">
        {brands.map((brand) => <li key={brandKey(brand)} className="flex items-center gap-2 rounded-lg border border-border p-2">
          <button type="button" className="min-w-0 rounded-md p-1 text-left hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
            onClick={() => onSelectBrand(brandKey(brand))}>
            <BrandName brand={brand} />
          </button>
          <BrandLink brand={brand} />
          <span className="flex-1 text-sm text-muted-foreground">({grouped.get(brandKey(brand))?.length ?? 0})</span>
          {brand.kind === "local" && <>
            <Button type="button" variant="outline" size="icon" aria-label={t("brands.edit", { name: brand.name })} onClick={() => edit(brand)}><Pencil aria-hidden="true" /></Button>
            <Button type="button" variant="outline" size="icon" aria-label={t("brands.delete", { name: brand.name })} onClick={() => { setDeleteError(null); setDeleting(brand); }}><Trash2 aria-hidden="true" /></Button>
          </>}
        </li>)}
        {(grouped.get("unassigned")?.length ?? 0) > 0 && <li>
          <button type="button" className="w-full rounded-lg border border-border p-3 text-left hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
            onClick={() => onSelectBrand("unassigned")}>{t("brands.unassigned")} <span className="text-sm text-muted-foreground">({grouped.get("unassigned")?.length})</span></button>
        </li>}
      </ul>
    </>}
    <Dialog.Root open={editing !== null} onOpenChange={(open) => { if (!open && !saving) setEditing(null); }}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t(editing === "new" ? "brands.add" : "brands.editTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">{t("brands.localDescription")}</Dialog.Description>
          <label className="space-y-1 text-sm"><span>{t("brands.name")}</span><Input value={name} disabled={saving} onChange={(event) => setName(event.target.value)} /></label>
          <label className="space-y-1 text-sm"><span>{t("brands.furigana")}</span><Input value={furigana} disabled={saving} onChange={(event) => setFurigana(event.target.value)} /></label>
          {saveError && <p role="alert" className="text-sm text-destructive">{t(saveError)}</p>}
          <div className="flex justify-end gap-2"><Button type="button" variant="outline" disabled={saving} onClick={() => setEditing(null)}>{t("common.cancel")}</Button>
            <Button type="button" disabled={saving} onClick={() => void save()}>{t("brands.save")}</Button></div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
    <AlertDialog.Root open={deleting !== null} onOpenChange={(open) => { if (!open && !saving) setDeleting(null); }}>
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <AlertDialog.Title className="text-lg font-semibold">{t("brands.deleteTitle")}</AlertDialog.Title>
          <AlertDialog.Description className="text-sm text-muted-foreground">{t("brands.deleteConfirmation", { name: deleting?.name })}</AlertDialog.Description>
          {deleteError && <p role="alert" className="text-sm text-destructive">{t(deleteError)}</p>}
          <div className="flex justify-end gap-2"><Button type="button" variant="outline" disabled={saving} onClick={() => setDeleting(null)}>{t("common.cancel")}</Button>
            <Button type="button" variant="destructive" disabled={saving} onClick={() => void remove()}>{t("brands.deleteButton")}</Button></div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  </section>;
}
