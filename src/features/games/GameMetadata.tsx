import { useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useGameData, reloadGameData } from "@/gameData";
import { BrandLink, BrandName } from "../brands/BrandName";
import {
  brandKey,
  gameBrandFromSnapshot,
  sortBrands,
  type BrandSelection,
  type InitialGameBrand,
} from "../brands/brands";
import { GamePageLink } from "./GamePageLink";
import { erogamescapeGameUrl, vndbGameUrl } from "./linkResults";

export function GameMetadata({
  gameId,
  initialBrand,
  brandDialogOpen,
  onBrandDialogOpenChange,
  onOpenBrand,
}: {
  gameId: string;
  initialBrand?: InitialGameBrand;
  brandDialogOpen: boolean;
  onBrandDialogOpenChange: (open: boolean) => void;
  onOpenBrand: (key: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const { data, error: loadError } = useGameData();
  const snapshot = data?.brands;
  const error = Boolean(loadError) && !snapshot;
  const [saveError, setSaveError] = useState(false);
  const [saving, setSaving] = useState(false);

  async function choose(selection: BrandSelection) {
    if (saving) return;
    setSaving(true);
    setSaveError(false);
    try {
      await invoke("set_game_brand", { gameId, selection });
      onBrandDialogOpenChange(false);
      void reloadGameData();
    } catch (reason) {
      console.error("Failed to save game brand:", reason);
      setSaveError(true);
    } finally {
      setSaving(false);
    }
  }

  const linked = data?.gamesById.get(gameId);
  const game = snapshot?.games.find((item) => item.gameId === gameId);
  const displayedBrand = error ? undefined : snapshot ? gameBrandFromSnapshot(snapshot, gameId) : initialBrand;
  const effective = displayedBrand?.status === "assigned" ? displayedBrand.brand : null;
  const sorted = sortBrands(
    (snapshot?.brands ?? []).filter((brand) => brand.kind !== "vndb"),
    i18n.resolvedLanguage ?? i18n.language,
    t("brands.unknownName"),
  );

  return (
    <>
      <div className="space-y-1 text-sm">
        {error ? (
          <div role="alert" className="text-destructive">
            {t("brands.loadError")}{" "}
            <Button type="button" variant="outline" size="sm" onClick={() => void reloadGameData()}>
              {t("audio.retry")}
            </Button>
          </div>
        ) : !displayedBrand ? (
          <p className="text-muted-foreground">{t("brands.loading")}</p>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <span>{t("brands.gameBrand")}:</span>
            {effective ? (
              <button
                type="button"
                className="min-w-0 max-w-full rounded-sm text-left focus-visible:outline-2 focus-visible:outline-ring"
                onClick={() => onOpenBrand(brandKey(effective))}
              >
                <BrandName brand={effective} nameClassName="underline underline-offset-4" />
              </button>
            ) : (
              <span>{t(displayedBrand.status === "not_found" ? "brands.notFound" : "brands.unassigned")}</span>
            )}
          </div>
        )}
        <Dialog.Root
          open={brandDialogOpen}
          onOpenChange={(value) => {
            if (!saving) {
              if (!value) setSaveError(false);
              onBrandDialogOpenChange(value);
            }
          }}
        >
          <Dialog.Portal>
            <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
            <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
              <Dialog.Title className="text-lg font-semibold">{t("brands.selectTitle")}</Dialog.Title>
              <Dialog.Description className="text-sm text-muted-foreground">
                {t("brands.selectDescription")}
              </Dialog.Description>
              {saveError && (
                <p role="alert" className="text-sm text-destructive">
                  {t("brands.saveError")}
                </p>
              )}
              {error ? (
                <div role="alert" className="text-sm text-destructive">
                  {t("brands.loadError")}{" "}
                  <Button type="button" variant="outline" size="sm" onClick={() => void reloadGameData()}>
                    {t("audio.retry")}
                  </Button>
                </div>
              ) : !game ? (
                <p className="text-sm text-muted-foreground">{t("brands.loading")}</p>
              ) : (
                <div className="space-y-1">
                  <Button
                    type="button"
                    variant="outline"
                    disabled={saving}
                    className="w-full justify-between"
                    onClick={() => void choose({ kind: "auto" })}
                  >
                    {t("brands.automaticOption")}
                    {game.selection.kind === "auto" && <Check aria-label={t("brands.selected")} />}
                  </Button>
                  {sorted.map((brand) => (
                    <div
                      key={brandKey(brand)}
                      className="flex min-h-9 items-center gap-2 rounded-lg border border-border bg-background pr-2"
                    >
                      <Button
                        type="button"
                        variant="ghost"
                        disabled={saving}
                        className="h-auto min-h-9 min-w-0 flex-1 justify-between whitespace-normal"
                        onClick={() => void choose({ kind: brand.kind, id: brand.id })}
                      >
                        <BrandName brand={brand} />
                        {brandKey(game.selection) === brandKey(brand) && <Check aria-label={t("brands.selected")} />}
                      </Button>
                      <BrandLink brand={brand} disabled={saving} />
                    </div>
                  ))}
                </div>
              )}
              <div className="flex justify-end">
                <Button
                  type="button"
                  variant="outline"
                  disabled={saving}
                  onClick={() => {
                    setSaveError(false);
                    onBrandDialogOpenChange(false);
                  }}
                >
                  {t("common.close")}
                </Button>
              </div>
            </Dialog.Popup>
          </Dialog.Portal>
        </Dialog.Root>
      </div>
      <div className="space-y-1 text-sm">
        <div className="flex flex-wrap items-start gap-x-4 gap-y-1">
          {linked && linked.linkedId === null && !linked.vndbId && (
            <p className="text-muted-foreground">{t("erogamescape.notLinked")}</p>
          )}
          {linked && linked.linkedId !== null && (
            <>
              <span className="text-muted-foreground">ErogameScape:</span>
              <GamePageLink
                key={linked.linkedId}
                site="ErogameScape"
                id={linked.linkedId}
                title={linked.title?.trim() || String(linked.linkedId)}
                url={erogamescapeGameUrl(linked.linkedId)}
              />
            </>
          )}
          {effective?.kind === "erogamescape" && (
            <BrandLink key={brandKey(effective)} brand={effective} label={t("brands.gameBrand")} />
          )}
        </div>
        {linked?.vndbId && (
          <div className="flex flex-wrap items-start gap-x-4 gap-y-1">
            <span className="text-muted-foreground">VNDB:</span>
            <GamePageLink
              key={linked.vndbId}
              site="VNDB"
              id={linked.vndbId}
              title={linked.title?.trim() || linked.vndbId}
              url={vndbGameUrl(linked.vndbId)}
            />
          </div>
        )}
      </div>
    </>
  );
}
