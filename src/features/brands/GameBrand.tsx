import { useCallback, useEffect, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useGameTitlesChanged } from "../games/useGameTitlesChanged";
import { useErogamescapeUpdate } from "../settings/general/erogamescapeUpdate";
import { BrandLink, BrandName } from "./BrandName";
import { brandKey, sortBrands, type BrandSelection, type BrandSnapshot } from "./brands";

export function GameBrand({ gameId, revision }: { gameId: string; revision: number }) {
  const { t, i18n } = useTranslation();
  const titles = useGameTitlesChanged();
  const { update } = useErogamescapeUpdate();
  const [snapshot, setSnapshot] = useState<BrandSnapshot | null>(null);
  const [error, setError] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [open, setOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [retry, setRetry] = useState(0);

  const load = useCallback(async () => {
    const result = await invoke<BrandSnapshot>("get_brands");
    if (!result.games.some((game) => game.gameId === gameId)) throw new Error("Game not found");
    return result;
  }, [gameId]);

  useEffect(() => {
    if (!titles.initialized) return;
    let active = true;
    load().then((result) => {
      if (active) { setSnapshot(result); setError(false); }
    }).catch((reason: unknown) => {
      console.error("Failed to load game brand:", reason);
      if (active) { setSnapshot(null); setError(true); }
    });
    return () => { active = false; };
  }, [load, revision, retry, titles.initialized, titles.revision, update.generation, update.status]);

  async function choose(selection: BrandSelection) {
    if (saving) return;
    setSaving(true);
    setSaveError(false);
    try {
      await invoke("set_game_brand", { gameId, selection });
      setOpen(false);
      setRetry((value) => value + 1);
    } catch (reason) {
      console.error("Failed to save game brand:", reason);
      setSaveError(true);
    } finally {
      setSaving(false);
    }
  }

  const game = snapshot?.games.find((item) => item.gameId === gameId);
  const effectiveKey = game?.effective ? brandKey(game.effective) : null;
  const effective = effectiveKey ? snapshot?.brands.find((item) => brandKey(item) === effectiveKey) : null;
  const sorted = sortBrands(snapshot?.brands ?? [], i18n.resolvedLanguage ?? i18n.language, t("brands.unknownName"));

  return <div className="space-y-1 text-sm">
    {error ? <div role="alert" className="text-destructive">
      {t("brands.loadError")} <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>
    </div> : !game ? <p className="text-muted-foreground">{t("brands.loading")}</p> : <>
      <div className="flex flex-wrap items-center gap-2">
        <span>{t("brands.gameBrand")}:</span>
        {effective ? <BrandName brand={effective} /> : <span>{t(effectiveKey ? "brands.notFound" : "brands.unassigned")}</span>}
        {effective && <BrandLink key={brandKey(effective)} brand={effective} />}
        <span className="text-muted-foreground">{t(game.selection.kind === "auto" ? "brands.automatic"
          : game.selection.kind === "local" ? "brands.manualLocal" : "brands.manualErogamescape")}</span>
        <Button type="button" variant="outline" size="sm" onClick={() => { setSaveError(false); setOpen(true); }}>{t("brands.change")}</Button>
      </div>
      <Dialog.Root open={open} onOpenChange={(value) => { if (!saving) setOpen(value); }}>
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">{t("brands.selectTitle")}</Dialog.Title>
            <Dialog.Description className="text-sm text-muted-foreground">{t("brands.selectDescription")}</Dialog.Description>
            {saveError && <p role="alert" className="text-sm text-destructive">{t("brands.saveError")}</p>}
            <div className="space-y-1">
              <Button type="button" variant="outline" disabled={saving} className="w-full justify-between" onClick={() => void choose({ kind: "auto" })}>
                {t("brands.automaticOption")}{game.selection.kind === "auto" && <Check aria-label={t("brands.selected")} />}
              </Button>
              {sorted.map((brand) => <div key={brandKey(brand)} className="flex min-h-9 items-center gap-2 rounded-lg border border-border bg-background pr-2">
                <Button type="button" variant="ghost" disabled={saving}
                  className="h-auto min-h-9 min-w-0 flex-1 justify-between whitespace-normal" onClick={() => void choose({ kind: brand.kind, id: brand.id })}>
                  <BrandName brand={brand} />{brandKey(game.selection) === brandKey(brand) && <Check aria-label={t("brands.selected")} />}
                </Button>
                <BrandLink brand={brand} disabled={saving} />
              </div>)}
            </div>
            <div className="flex justify-end"><Button type="button" variant="outline" disabled={saving} onClick={() => setOpen(false)}>{t("common.close")}</Button></div>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>}
  </div>;
}
