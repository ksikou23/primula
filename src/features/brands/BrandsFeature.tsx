import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { Select } from "@base-ui/react/select";
import {
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  Building2,
  Check,
  ChevronDown,
  ImageOff,
  Pencil,
  Plus,
  Tag,
  Tags,
  Trash2,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettingsSnapshot } from "@/settings";
import type { InitialGameDetails } from "../games/GameDetailFeature";
import { useGameData, reloadGameData, type Game } from "@/gameData";
import { GameThumbnail } from "../games/GameThumbnail";
import { visibleThumbnailCount } from "../games/thumbnailTargets";
import { showsRomanized } from "../games/gameLanguage";
import { GamesFeature } from "../games/GamesFeature";
import { formatPlaytime } from "../playtime/playtime";
import { setVisibleThumbnailTargets } from "../games/useThumbnailCache";
import { BrandLink, BrandName } from "./BrandName";
import { brandKey, gameBrandFromSnapshot, sortBrands, type Brand } from "./brands";

export function BrandsFeature({
  onOpenGame,
  selectedBrand,
  onSelectBrand,
}: {
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
  selectedBrand: string | null;
  onSelectBrand: (key: string | null) => void;
}) {
  const { t, i18n } = useTranslation();
  const { playtime: playtimeSettings } = useSettingsSnapshot();
  const { data, error } = useGameData();
  const loadError = Boolean(error) && data === null;
  const [editing, setEditing] = useState<Brand | "new" | null>(null);
  const [name, setName] = useState("");
  const [furigana, setFurigana] = useState("");
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Brand | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [sortSelection, setSortSelection] = useState<
    "title" | "furigana" | "games" | "recentlyPlayed" | "releaseDate" | "playtime"
  >("games");
  const [sortReversed, setSortReversed] = useState(false);
  const [thumbnailRevisions, setThumbnailRevisions] = useState<Record<string, number>>({});
  const [thumbnailResync, setThumbnailResync] = useState(0);
  const brandGridRef = useRef<HTMLUListElement>(null);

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
  const brands = sortBrands(
    data?.brands.brands ?? [],
    i18n.resolvedLanguage ?? i18n.language,
    t("brands.unknownName"),
  ).filter((brand) => brand.kind === "local" || (grouped.get(brandKey(brand))?.length ?? 0) > 0);
  const brandMetrics = useMemo(() => {
    const metrics = new Map<
      string,
      {
        gameCount: number;
        latestPlayedAt: string | null;
        latestReleaseDate: string | null;
        latestGame: Game | null;
        totalPlaytimeSeconds: number;
      }
    >();
    for (const [key, games] of grouped) {
      if (key === "unassigned") continue;
      let latestPlayedAt: string | null = null;
      let latestReleaseDate: string | null = null;
      let latestGame: Game | null = null;
      const fallbackGame = games[0] ?? null;
      let totalPlaytimeSeconds = 0;
      for (const game of games) {
        if (game.lastPlayedAt && (!latestPlayedAt || game.lastPlayedAt > latestPlayedAt))
          latestPlayedAt = game.lastPlayedAt;
        if (game.releaseDate && (!latestReleaseDate || game.releaseDate > latestReleaseDate)) {
          latestReleaseDate = game.releaseDate;
          latestGame = game;
        }
        totalPlaytimeSeconds += game.totalPlaytimeSeconds;
      }
      metrics.set(key, {
        gameCount: games.length,
        latestPlayedAt,
        latestReleaseDate,
        latestGame: latestGame ?? fallbackGame,
        totalPlaytimeSeconds,
      });
    }
    return metrics;
  }, [grouped]);
  const sortDescending = sortSelection === "title" || sortSelection === "furigana" ? sortReversed : !sortReversed;
  const displayedBrands = useMemo(() => {
    const locale = i18n.resolvedLanguage ?? i18n.language;
    const nameCollator = new Intl.Collator(locale, { numeric: true, sensitivity: "accent" });
    const furiganaCollator = new Intl.Collator("ja", { numeric: true, sensitivity: "accent" });
    const unknownName = t("brands.unknownName");
    const getMetrics = (brand: Brand) => brandMetrics.get(brandKey(brand));
    const getName = (brand: Brand) => brand.name?.trim() || unknownName;
    return [...brands].sort((a, b) => {
      const leftMetrics = getMetrics(a);
      const rightMetrics = getMetrics(b);
      let comparison = 0;
      if (sortSelection === "title") {
        comparison = nameCollator.compare(getName(a), getName(b));
      } else if (sortSelection === "furigana") {
        const leftReading = a.furigana?.trim() || getName(a);
        const rightReading = b.furigana?.trim() || getName(b);
        comparison = furiganaCollator.compare(leftReading, rightReading);
      } else if (sortSelection === "games") {
        comparison = (leftMetrics?.gameCount ?? 0) - (rightMetrics?.gameCount ?? 0);
      } else if (sortSelection === "playtime") {
        comparison = (leftMetrics?.totalPlaytimeSeconds ?? 0) - (rightMetrics?.totalPlaytimeSeconds ?? 0);
      } else {
        const leftDate =
          sortSelection === "recentlyPlayed"
            ? (leftMetrics?.latestPlayedAt ?? null)
            : (leftMetrics?.latestReleaseDate ?? null);
        const rightDate =
          sortSelection === "recentlyPlayed"
            ? (rightMetrics?.latestPlayedAt ?? null)
            : (rightMetrics?.latestReleaseDate ?? null);
        if (leftDate === null && rightDate !== null) return 1;
        if (leftDate !== null && rightDate === null) return -1;
        if (leftDate !== null && rightDate !== null)
          comparison = leftDate < rightDate ? -1 : leftDate > rightDate ? 1 : 0;
      }
      if (comparison !== 0) return sortDescending ? -comparison : comparison;
      return nameCollator.compare(getName(a), getName(b)) || brandKey(a).localeCompare(brandKey(b));
    });
  }, [brandMetrics, brands, i18n.language, i18n.resolvedLanguage, sortDescending, sortSelection, t]);
  const current = data?.brands.brands.find((brand) => brandKey(brand) === selectedBrand);
  const unassignedCount = grouped.get("unassigned")?.length ?? 0;
  const formatCount = (count: number) => new Intl.NumberFormat(i18n.resolvedLanguage ?? i18n.language).format(count);
  const selectedGameIds = useMemo(
    () => new Set((grouped.get(selectedBrand ?? "") ?? []).map((game) => game.gameId)),
    [grouped, selectedBrand],
  );

  useLayoutEffect(() => {
    if (selectedBrand !== null) return;
    const grid = brandGridRef.current;
    if (!grid) {
      setVisibleThumbnailTargets([]);
      return;
    }

    function measure() {
      if (!grid || grid.getBoundingClientRect().width <= 0 || window.innerHeight <= 0) return;
      const tops = Array.from(grid.children, (element) => element.getBoundingClientRect().top + window.scrollY);
      const count = visibleThumbnailCount(tops, window.scrollY + window.innerHeight);
      setVisibleThumbnailTargets(
        displayedBrands
          .slice(0, count)
          .map((brand) => brandMetrics.get(brandKey(brand))?.latestGame?.gameId)
          .filter((gameId): gameId is string => gameId !== undefined),
      );
    }

    let frame: number | undefined;
    function scheduleMeasure() {
      if (frame !== undefined) return;
      frame = window.requestAnimationFrame(() => {
        frame = undefined;
        measure();
      });
    }

    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(measure);
    observer?.observe(grid);
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", scheduleMeasure, { passive: true });
    measure();
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", scheduleMeasure);
      if (frame !== undefined) window.cancelAnimationFrame(frame);
      setVisibleThumbnailTargets([]);
    };
  }, [brandMetrics, displayedBrands, selectedBrand]);

  useEffect(() => {
    if (selectedBrand !== null) return;
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let failed = false;

    async function connect() {
      try {
        const stop = await listen<string[]>("thumbnail-invalidated", ({ payload }) => {
          if (cancelled) return;
          setThumbnailRevisions((current) => {
            const next = { ...current };
            for (const id of payload) next[id] = (next[id] ?? 0) + 1;
            return next;
          });
        });
        if (cancelled) {
          void Promise.resolve()
            .then(stop)
            .catch((error: unknown) => {
              console.error("Failed to unsubscribe from brand thumbnail updates:", error);
            });
          return;
        }
        unlisten = stop;
        if (failed) setThumbnailResync((current) => current + 1);
      } catch (error) {
        if (cancelled) return;
        console.error("Failed to subscribe to brand thumbnail updates:", error);
        failed = true;
        retry = setTimeout(() => void connect(), 10_000);
      }
    }

    void connect();
    return () => {
      cancelled = true;
      if (retry !== undefined) clearTimeout(retry);
      if (unlisten) {
        void Promise.resolve()
          .then(unlisten)
          .catch((error: unknown) => {
            console.error("Failed to unsubscribe from brand thumbnail updates:", error);
          });
      }
    };
  }, [selectedBrand]);

  useEffect(() => {
    if (selectedBrand !== null && (!data || (selectedBrand !== "unassigned" && !current))) {
      setVisibleThumbnailTargets([]);
    }
  }, [current, data, selectedBrand]);

  function edit(brand: Brand | "new") {
    setEditing(brand);
    setName(brand === "new" ? "" : (brand.name ?? ""));
    setFurigana(brand === "new" ? "" : (brand.furigana ?? ""));
    setSaveError(null);
  }

  async function save() {
    if (!editing || saving) return;
    setSaving(true);
    setSaveError(null);
    try {
      await invoke("save_local_brand", { id: editing === "new" ? null : editing.id, name, furigana });
      setEditing(null);
      void reloadGameData();
    } catch (error) {
      console.error("Failed to save local brand:", error);
      setSaveError(
        error === "duplicate_name"
          ? "brands.duplicateName"
          : error === "invalid_name"
            ? "brands.invalidName"
            : "brands.saveError",
      );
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
      void reloadGameData();
    } catch (error) {
      console.error("Failed to delete local brand:", error);
      setDeleteError(error === "brand_in_use" ? "brands.inUse" : "brands.deleteError");
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="@container mx-auto w-full max-w-[1856px] space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">{t("brands.title")}</h1>
      {loadError ? (
        <div role="alert" className="space-y-2 text-sm text-destructive">
          <p>{t("brands.loadError")}</p>
          <Button type="button" variant="outline" size="sm" onClick={() => void reloadGameData()}>
            {t("audio.retry")}
          </Button>
        </div>
      ) : !data ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t("brands.loading")}
        </p>
      ) : selectedBrand !== null ? (
        <>
          <Button type="button" variant="outline" size="sm" onClick={() => onSelectBrand(null)}>
            <ArrowLeft aria-hidden="true" />
            {t("brands.back")}
          </Button>
          {selectedBrand === "unassigned" ? (
            <h2 className="text-xl font-semibold">{t("brands.unassigned")}</h2>
          ) : current ? (
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-xl font-semibold">
                <BrandName brand={current} />
              </h2>
              <BrandLink key={brandKey(current)} brand={current} />
              {current.kind === "local" && (
                <>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    aria-label={t("brands.edit", { name: current.name })}
                    onClick={() => edit(current)}
                  >
                    <Pencil aria-hidden="true" />
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    aria-label={t("brands.delete", { name: current.name })}
                    onClick={() => {
                      setDeleteError(null);
                      setDeleting(current);
                    }}
                  >
                    <Trash2 aria-hidden="true" />
                  </Button>
                </>
              )}
            </div>
          ) : (
            <p role="alert" className="text-sm text-destructive">
              {t("brands.notFound")}
            </p>
          )}
          {(selectedBrand === "unassigned" || current) && (
            <GamesFeature
              onOpenGame={(gameId, initialGame) =>
                onOpenGame(
                  gameId,
                  initialGame && { ...initialGame, initialBrand: gameBrandFromSnapshot(data.brands, gameId) },
                )
              }
              gameIds={selectedGameIds}
            />
          )}
        </>
      ) : (
        <>
          <div className="space-y-6">
            <div className="rounded-2xl border border-primary/15 bg-gradient-to-br from-primary/10 via-card to-card p-6 shadow-sm">
              <div className="flex items-center gap-4">
                <span className="hidden rounded-xl bg-primary/10 p-3 text-primary sm:inline-flex">
                  <Tags aria-hidden="true" className="size-6" />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div className="rounded-xl border border-border/70 bg-background/70 p-3">
                      <div className="flex items-center gap-2 text-muted-foreground">
                        <Building2 aria-hidden="true" className="size-4" />
                        <span className="text-xs">{t("brands.brandCount")}</span>
                      </div>
                      <p className="mt-1 text-xl font-semibold tabular-nums">{formatCount(brands.length)}</p>
                    </div>
                    <div className="rounded-xl border border-border/70 bg-background/70 p-3">
                      <div className="flex items-center gap-2 text-muted-foreground">
                        <Tag aria-hidden="true" className="size-4" />
                        <span className="text-xs">{t("brands.unassignedCount")}</span>
                      </div>
                      <p className="mt-1 text-xl font-semibold tabular-nums">
                        {formatCount(unassignedCount)}
                        <span className="text-sm font-normal text-muted-foreground">
                          {" "}
                          / {formatCount(data?.games.length ?? 0)}
                        </span>
                      </p>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <label htmlFor="brands-sort" className="text-muted-foreground">
                  {t("brands.sortBy")}
                </label>
                <Select.Root
                  value={sortSelection}
                  onValueChange={(value) => {
                    if (
                      value === "title" ||
                      value === "furigana" ||
                      value === "games" ||
                      value === "recentlyPlayed" ||
                      value === "releaseDate" ||
                      value === "playtime"
                    ) {
                      setSortSelection(value);
                      setSortReversed(false);
                    }
                  }}
                >
                  <Select.Trigger
                    id="brands-sort"
                    className="flex h-10 min-w-44 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm"
                  >
                    <Select.Value>{t(`brands.sort.${sortSelection}`)}</Select.Value>
                    <Select.Icon>
                      <ChevronDown aria-hidden="true" className="size-4" />
                    </Select.Icon>
                  </Select.Trigger>
                  <Select.Portal>
                    <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
                      <Select.Popup className="min-w-44 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                        {(["games", "recentlyPlayed", "title", "furigana", "releaseDate", "playtime"] as const)
                          .filter(
                            (value) => value !== "furigana" || !showsRomanized(i18n.resolvedLanguage ?? i18n.language),
                          )
                          .map((value) => (
                            <Select.Item
                              key={value}
                              value={value}
                              className="flex cursor-default items-center justify-between gap-2 rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent"
                            >
                              <Select.ItemText>{t(`brands.sort.${value}`)}</Select.ItemText>
                              <Select.ItemIndicator>
                                <Check aria-hidden="true" className="size-4" />
                              </Select.ItemIndicator>
                            </Select.Item>
                          ))}
                      </Select.Popup>
                    </Select.Positioner>
                  </Select.Portal>
                </Select.Root>
                <Button
                  type="button"
                  variant="outline"
                  className="h-10"
                  onClick={() => setSortReversed((reversed) => !reversed)}
                  aria-label={t(sortDescending ? "brands.sort.switchToAscending" : "brands.sort.switchToDescending")}
                >
                  {sortDescending ? <ArrowDown aria-hidden="true" /> : <ArrowUp aria-hidden="true" />}
                  {t(sortDescending ? "brands.sort.descending" : "brands.sort.ascending")}
                </Button>
              </div>
              <Button type="button" onClick={() => edit("new")}>
                <Plus aria-hidden="true" />
                {t("brands.add")}
              </Button>
            </div>

            {brands.length === 0 && unassignedCount === 0 ? (
              <p className="rounded-xl border border-dashed border-border p-8 text-center text-sm text-muted-foreground">
                {t("brands.empty")}
              </p>
            ) : (
              <ul
                ref={brandGridRef}
                className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4 @[1848px]:grid-cols-5"
              >
                {displayedBrands.map((brand) => {
                  const gameCount = grouped.get(brandKey(brand))?.length ?? 0;
                  const latestGame = brandMetrics.get(brandKey(brand))?.latestGame;
                  return (
                    <li
                      key={brandKey(brand)}
                      onClick={() => onSelectBrand(brandKey(brand))}
                      className="group relative flex h-40 min-w-0 cursor-pointer gap-3 rounded-xl border border-border bg-card p-3 shadow-sm transition-colors hover:border-primary/40 hover:bg-accent/30 sm:gap-4 sm:p-4"
                    >
                      <button
                        type="button"
                        className="absolute inset-0 z-0 rounded-xl focus-visible:outline-2 focus-visible:outline-ring"
                        aria-label={t("brands.openDetail", { name: brand.name?.trim() || t("brands.unknownName") })}
                      />
                      {latestGame ? (
                        <div className="h-fit shrink-0 self-center">
                          <GameThumbnail
                            gameId={latestGame.gameId}
                            revision={`${thumbnailResync}-${thumbnailRevisions[latestGame.gameId] ?? 0}`}
                            compact
                            deferUntilVisible
                          />
                        </div>
                      ) : (
                        <div
                          aria-hidden="true"
                          className="flex h-30 w-20 shrink-0 self-center items-center justify-center rounded-md bg-muted"
                        >
                          <ImageOff className="size-6 text-muted-foreground" />
                        </div>
                      )}
                      <div className="pointer-events-none relative z-10 flex min-w-0 flex-1 flex-col justify-between gap-3">
                        <div className="h-11 min-w-0" title={brand.name?.trim() || t("brands.unknownName")}>
                          <BrandName
                            brand={brand}
                            nameClassName="line-clamp-2 max-w-full text-base font-semibold leading-snug"
                          />
                        </div>
                        <div className="flex min-w-0 flex-col items-end gap-0 border-t border-border/70 pt-2 text-right">
                          <p className="max-w-full truncate text-sm font-medium tabular-nums text-muted-foreground">
                            {t("brands.gamesCount", { count: gameCount, formattedCount: formatCount(gameCount) })}
                          </p>
                          <p className="max-w-full truncate text-xs tabular-nums text-muted-foreground">
                            {t("brands.totalPlaytime")}:{" "}
                            {formatPlaytime(
                              brandMetrics.get(brandKey(brand))?.totalPlaytimeSeconds ?? 0,
                              playtimeSettings,
                              t,
                            )}
                          </p>
                          <div className="flex min-w-0 max-w-full items-center justify-end gap-1">
                            <p className="min-w-0 truncate text-xs text-muted-foreground">
                              {t(brand.kind === "local" ? "brands.local" : "brands.erogamescape")}
                            </p>
                            <span
                              className="pointer-events-auto relative z-20"
                              onClick={(event) => event.stopPropagation()}
                            >
                              <BrandLink brand={brand} compact />
                            </span>
                          </div>
                        </div>
                      </div>
                    </li>
                  );
                })}
                {unassignedCount > 0 && (
                  <li>
                    <button
                      type="button"
                      className="flex min-h-36 w-full flex-col justify-between rounded-xl border border-dashed border-border bg-muted/30 p-4 text-left transition-colors hover:border-primary/40 hover:bg-accent/30 focus-visible:outline-2 focus-visible:outline-ring"
                      onClick={() => onSelectBrand("unassigned")}
                    >
                      <span className="text-base font-semibold">{t("brands.unassigned")}</span>
                      <span className="flex w-full items-center justify-between border-t border-border/70 pt-3 text-sm text-muted-foreground">
                        <span>{t("brands.unassignedDescription")}</span>
                        <span className="font-medium tabular-nums">
                          {t("brands.gamesCount", {
                            count: unassignedCount,
                            formattedCount: formatCount(unassignedCount),
                          })}
                        </span>
                      </span>
                    </button>
                  </li>
                )}
              </ul>
            )}
          </div>
        </>
      )}
      <Dialog.Root
        open={editing !== null}
        onOpenChange={(open) => {
          if (!open && !saving) setEditing(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <Dialog.Title className="text-lg font-semibold">
              {t(editing === "new" ? "brands.add" : "brands.editTitle")}
            </Dialog.Title>
            <Dialog.Description className="text-sm text-muted-foreground">
              {t("brands.localDescription")}
            </Dialog.Description>
            <form
              className="flex flex-col gap-4"
              onSubmit={(event) => {
                event.preventDefault();
                void save();
              }}
            >
              <label className="space-y-1 text-sm">
                <span>{t("brands.name")}</span>
                <Input value={name} disabled={saving} onChange={(event) => setName(event.target.value)} />
              </label>
              <label className="space-y-1 text-sm">
                <span>{t("brands.furigana")}</span>
                <Input value={furigana} disabled={saving} onChange={(event) => setFurigana(event.target.value)} />
              </label>
              {saveError && (
                <p role="alert" className="text-sm text-destructive">
                  {t(saveError)}
                </p>
              )}
              <div className="flex justify-end gap-2">
                <Button type="button" variant="outline" disabled={saving} onClick={() => setEditing(null)}>
                  {t("common.cancel")}
                </Button>
                <Button type="submit" disabled={saving}>
                  {t("brands.save")}
                </Button>
              </div>
            </form>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
      <AlertDialog.Root
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open && !saving) setDeleting(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">{t("brands.deleteTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("brands.deleteConfirmation", { name: deleting?.name })}
            </AlertDialog.Description>
            {deleteError && (
              <p role="alert" className="text-sm text-destructive">
                {t(deleteError)}
              </p>
            )}
            <div className="flex justify-end gap-2">
              <Button type="button" variant="outline" disabled={saving} onClick={() => setDeleting(null)}>
                {t("common.cancel")}
              </Button>
              <Button type="button" variant="destructive" disabled={saving} onClick={() => void remove()}>
                {t("brands.deleteButton")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}
