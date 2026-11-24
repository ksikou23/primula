import { useCallback, useEffect, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useGameTitlesChanged } from "./useGameTitlesChanged";
import { useErogamescapeUpdate } from "../settings/general/erogamescapeUpdate";
import { BrandLink, BrandName } from "../brands/BrandName";
import { brandKey, gameBrandFromSnapshot, sortBrands, type BrandSelection, type BrandSnapshot, type InitialGameBrand } from "../brands/brands";
import { ErogamescapeLink } from "./ErogamescapeLink";

export function GameMetadata({ gameId, revision, executablePath, initialLinkedId, initialBrand, brandDialogOpen, onBrandDialogOpenChange, onOpenBrand }: {
  gameId: string;
  revision: number;
  executablePath: string;
  initialLinkedId: number | null;
  initialBrand?: InitialGameBrand;
  brandDialogOpen: boolean;
  onBrandDialogOpenChange: (open: boolean) => void;
  onOpenBrand: (key: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const titles = useGameTitlesChanged();
  const { update } = useErogamescapeUpdate();
  const [snapshot, setSnapshot] = useState<BrandSnapshot | null>(null);
  const [initial] = useState(initialBrand);
  const [error, setError] = useState(false);
  const [saveError, setSaveError] = useState(false);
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
      onBrandDialogOpenChange(false);
      setRetry((value) => value + 1);
    } catch (reason) {
      console.error("Failed to save game brand:", reason);
      setSaveError(true);
    } finally {
      setSaving(false);
    }
  }

  const game = snapshot?.games.find((item) => item.gameId === gameId);
  const displayedBrand = error ? undefined : snapshot ? gameBrandFromSnapshot(snapshot, gameId) : initial;
  const effective = displayedBrand?.status === "assigned" ? displayedBrand.brand : null;
  const sorted = sortBrands(snapshot?.brands ?? [], i18n.resolvedLanguage ?? i18n.language, t("brands.unknownName"));

  return <>
    <div className="space-y-1 text-sm">
      {error ? <div role="alert" className="text-destructive">
        {t("brands.loadError")} <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>
      </div> : !displayedBrand ? <p className="text-muted-foreground">{t("brands.loading")}</p> :
        <div className="flex flex-wrap items-center gap-2">
          <span>{t("brands.gameBrand")}:</span>
          {effective ? <button type="button" className="min-w-0 max-w-full rounded-sm text-left focus-visible:outline-2 focus-visible:outline-ring"
            onClick={() => onOpenBrand(brandKey(effective))}><BrandName brand={effective} nameClassName="underline underline-offset-4" /></button>
            : <span>{t(displayedBrand.status === "not_found" ? "brands.notFound" : "brands.unassigned")}</span>}
        </div>}
      <Dialog.Root open={brandDialogOpen} onOpenChange={(value) => {
        if (!saving) {
          if (!value) setSaveError(false);
          onBrandDialogOpenChange(value);
        }
      }}>
          <Dialog.Portal>
            <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
            <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
              <Dialog.Title className="text-lg font-semibold">{t("brands.selectTitle")}</Dialog.Title>
              <Dialog.Description className="text-sm text-muted-foreground">{t("brands.selectDescription")}</Dialog.Description>
              {saveError && <p role="alert" className="text-sm text-destructive">{t("brands.saveError")}</p>}
              {error ? <div role="alert" className="text-sm text-destructive">
                {t("brands.loadError")} <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>
              </div> : !game ? <p className="text-sm text-muted-foreground">{t("brands.loading")}</p> : <div className="space-y-1">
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
              </div>}
              <div className="flex justify-end"><Button type="button" variant="outline" disabled={saving} onClick={() => { setSaveError(false); onBrandDialogOpenChange(false); }}>{t("common.close")}</Button></div>
            </Dialog.Popup>
          </Dialog.Portal>
      </Dialog.Root>
    </div>
    <p className="break-all text-sm text-muted-foreground">{executablePath}</p>
    <div className="flex flex-wrap items-start gap-x-4 gap-y-1 text-sm">
      <span className="text-muted-foreground">ErogameScape:</span>
      <ErogamescapeLink gameId={gameId} revision={revision} initialLinkedId={initialLinkedId} />
      {effective?.kind === "erogamescape" && <BrandLink key={brandKey(effective)} brand={effective} label={t("brands.gameBrand")} />}
    </div>
  </>;
}
