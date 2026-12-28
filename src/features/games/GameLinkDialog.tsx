import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tabs, TabsIndicator, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  reportVndbLinkNotice,
  trackErogamescapeOperation,
  useErogamescapeUpdate,
} from "@/features/settings/general/erogamescapeUpdate";
import { useSettingsSnapshot } from "@/settings";
import { GameUnlink } from "./GameUnlink";
import {
  displaySearchResults,
  linkedMetadataChanged,
  retainUnlinkedResult,
  type LinkInfo,
  type SearchResult,
} from "./linkResults";
import { linkSite, mainLinkSite, type LinkSite, type LinkSiteKind } from "./linkSites";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

/** Tells a browser check in front of ErogameScape, which retrying soon will not get past, from other failures. */
function linkErrorKind(reason: unknown) {
  return reason === "erogamescape_challenge" ? "challenge" : "failed";
}

function SearchResultItem({
  site,
  result,
  linked,
  busy,
  onChoose,
}: {
  site: LinkSite;
  result: SearchResult;
  linked?: boolean;
  busy: boolean;
  onChoose: (id: SearchResult["id"]) => void;
}) {
  const { t } = useTranslation();
  const titleRef = useRef<HTMLSpanElement>(null);
  const brandRef = useRef<HTMLSpanElement>(null);
  const [truncated, setTruncated] = useState({ title: false, brand: false });
  const [openError, setOpenError] = useState(false);

  async function openGamePage() {
    setOpenError(false);
    try {
      await openUrl(site.gameUrl(result.id));
    } catch (reason) {
      console.error(`Failed to open ${site.name} game page:`, reason);
      setOpenError(true);
    }
  }

  return (
    <div
      className={`col-span-3 grid min-w-0 grid-cols-subgrid grid-rows-[auto_auto_auto] rounded-lg border ${linked ? "border-foreground/60" : "border-border"}`}
    >
      <Tooltip
        open={truncated.title || truncated.brand}
        onOpenChange={(open) => {
          const title = titleRef.current;
          const brand = brandRef.current;
          setTruncated({
            title: open && title !== null && title.scrollHeight > title.clientHeight,
            brand: open && brand !== null && brand.scrollWidth > brand.clientWidth,
          });
        }}
      >
        <TooltipTrigger
          render={
            <button
              type="button"
              disabled={busy}
              onClick={() => onChoose(result.id)}
              className="col-span-3 col-start-1 row-span-3 row-start-1 grid w-full grid-cols-subgrid grid-rows-subgrid rounded-lg p-3 text-left hover:bg-muted disabled:opacity-50"
            >
              <span ref={titleRef} className="col-span-3 row-start-1 line-clamp-2 break-words font-medium">
                {result.title}
              </span>
              {linked && <span className="sr-only">{t("erogamescape.linked")}</span>}
              {result.brand && (
                <span ref={brandRef} className="col-span-3 row-start-2 min-w-0 truncate text-sm text-muted-foreground">
                  {result.brand}
                </span>
              )}
              <span className="col-span-3 row-start-3 grid grid-cols-subgrid text-sm text-muted-foreground">
                {(result.releaseDate || result.label) && (
                  <>
                    <span className="col-start-2 whitespace-nowrap">{result.releaseDate}</span>
                    <span className="col-start-3 min-w-0 break-words @max-[220px]:col-span-3 @max-[220px]:col-start-1 @max-[220px]:row-start-2">
                      {result.label}
                    </span>
                  </>
                )}
              </span>
            </button>
          }
        />
        <TooltipContent positionerClassName="z-[60]">
          <span className="flex min-w-0 flex-col gap-1 break-words">
            {truncated.title && <span>{result.title}</span>}
            {truncated.brand && <span>{result.brand}</span>}
          </span>
        </TooltipContent>
      </Tooltip>
      <button
        type="button"
        disabled={busy}
        onClick={() => void openGamePage()}
        aria-label={t("erogamescape.openGamePage", { site: site.name, title: result.title, id: result.id })}
        className="col-start-1 row-start-3 z-10 inline-flex w-fit min-w-0 items-center gap-1 self-start px-3 pb-3 text-sm text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50 @max-[400px]:pr-1"
      >
        ID: {result.id} <ExternalLink aria-hidden="true" className="size-3.5" />
      </button>
      {openError && (
        <p role="alert" className="col-span-3 row-start-4 px-3 pb-3 text-sm text-destructive">
          {t("erogamescape.openGamePageError", { site: site.name })}
        </p>
      )}
    </div>
  );
}

export function GameLinkDialog({
  gameId,
  onClose,
  onChanged,
}: {
  gameId: string;
  onClose: () => void;
  onChanged?: () => void;
}) {
  const { t, i18n } = useTranslation();
  const language = i18n.resolvedLanguage ?? i18n.language;
  const { values } = useSettingsSnapshot();
  const [siteKind, setSiteKind] = useState(() => mainLinkSite(values.mainLinkSite, language));
  const site = linkSite(siteKind, language, t("erogamescape.unknownType"));
  const titleChanges = useGameTitlesChanged();
  const { update, statusError } = useErogamescapeUpdate();
  const [query, setQuery] = useState("");
  const [info, setInfo] = useState<LinkInfo | null>(null);
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [visible, setVisible] = useState(100);
  const [busy, setBusy] = useState(true);
  const [linking, setLinking] = useState(false);
  const [unlinking, setUnlinking] = useState(false);
  const [retained, setRetained] = useState<SearchResult | null>(null);
  const [error, setError] = useState<"failed" | "challenge" | null>(null);
  const [infoError, setInfoError] = useState(false);
  const [infoLoading, setInfoLoading] = useState(true);
  const [infoRetry, setInfoRetry] = useState(0);
  const [preferSaved, setPreferSaved] = useState(false);
  const sequence = useRef(0);
  const infoSequence = useRef(0);
  const unlinkingRef = useRef(false);
  const pendingUnlink = useRef<SearchResult | null>(null);
  const initializedGame = useRef<string | null>(null);
  const previousInfo = useRef<LinkInfo | null>(null);
  const displayed = displaySearchResults(info, results, preferSaved);
  const linked = displayed.linked;
  const retainedResult = linked ? null : retained;
  const others = retainUnlinkedResult(retainedResult, displayed.others);
  const selectionDisabled = busy || linking || unlinking || infoLoading || infoError || info === null;

  function applyInfo(next: LinkInfo) {
    if (pendingUnlink.current) {
      if (next.linked === null) setRetained(pendingUnlink.current);
      pendingUnlink.current = null;
    }
    if (previousInfo.current && linkedMetadataChanged(previousInfo.current, next)) setPreferSaved(true);
    previousInfo.current = next;
    setInfo(next);
    setInfoError(false);
    setInfoLoading(false);
  }

  /**
   * Searches for the value. The first search passes the game, so the games its executable points
   * to, such as one with the DLsite product ID in its path, come first; a search typed afterwards
   * finds only what it names.
   */
  async function search(value: string, hintGameId?: string) {
    const request = ++sequence.current;
    setBusy(true);
    setError(null);
    setResults(null);
    setVisible(100);
    setPreferSaved(false);
    setRetained(null);
    pendingUnlink.current = null;
    try {
      const found = await site.search(value, hintGameId ?? null);
      if (request === sequence.current) setResults(found);
    } catch (reason) {
      console.error(`${site.name} search failed:`, reason);
      if (request === sequence.current) setError(linkErrorKind(reason));
    } finally {
      if (request === sequence.current) setBusy(false);
    }
  }

  useEffect(() => {
    initializedGame.current = null;
    previousInfo.current = null;
    pendingUnlink.current = null;
    setInfo(null);
    setQuery("");
    setResults(null);
    setVisible(100);
    setBusy(true);
    setInfoLoading(true);
    setInfoError(false);
    setError(null);
    setPreferSaved(false);
    setRetained(null);
    return () => {
      sequence.current += 1;
    };
  }, [gameId, siteKind]);

  useEffect(() => {
    if (unlinking) return;
    let active = true;
    const request = ++infoSequence.current;
    setInfoLoading(true);
    function failInfo(reason: unknown) {
      if (!active || request !== infoSequence.current) return;
      console.error(`Failed to load ${site.name} link:`, reason);
      setInfoError(true);
      setInfoLoading(false);
      if (initializedGame.current !== gameId) setBusy(false);
    }
    const timer = window.setTimeout(() => {
      failInfo(new Error("Link request timed out"));
      active = false;
    }, 10_000);
    site
      .getLink(gameId)
      .then((next) => {
        if (!active || request !== infoSequence.current) return;
        window.clearTimeout(timer);
        applyInfo(next);
        if (initializedGame.current !== gameId) {
          initializedGame.current = gameId;
          setQuery(next.searchTitle);
          if (next.searchTitle.trim()) void search(next.searchTitle, gameId);
          else setBusy(false);
        }
      })
      .catch((reason: unknown) => {
        window.clearTimeout(timer);
        failInfo(reason);
      });
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `site` follows `siteKind`; `search` is started once per game
  }, [gameId, siteKind, infoRetry, titleChanges.initialized, titleChanges.revision, unlinking]);

  async function choose(id: SearchResult["id"]) {
    if (selectionDisabled) return;
    if (id === info?.linked?.id) {
      onClose();
      return;
    }
    setBusy(true);
    setLinking(true);
    setError(null);
    try {
      const notice = await trackErogamescapeOperation(() => site.link(gameId, id));
      if (notice) reportVndbLinkNotice(notice);
      onChanged?.();
      onClose();
    } catch (reason) {
      console.error(`Failed to link ${site.name}:`, reason);
      setError(linkErrorKind(reason));
      setBusy(false);
      setLinking(false);
    }
  }

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open && !linking && !unlinkingRef.current) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("erogamescape.linkTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">
            {t("erogamescape.linkDescription")}
          </Dialog.Description>
          <Tabs value={siteKind} onValueChange={(value) => setSiteKind(value as LinkSiteKind)}>
            <TabsList variant="line" className="relative w-fit">
              <TabsTrigger value="erogamescape" disabled={linking || unlinking} className="flex-none px-3">
                ErogameScape
              </TabsTrigger>
              <TabsTrigger value="vndb" disabled={linking || unlinking} className="flex-none px-3">
                VNDB
              </TabsTrigger>
              <TabsIndicator />
            </TabsList>
          </Tabs>
          <form
            className="flex gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              if (!selectionDisabled && query.trim()) void search(query);
            }}
          >
            <Input
              aria-label={t("erogamescape.searchTitle")}
              value={query}
              disabled={selectionDisabled}
              onChange={(event) => setQuery(event.currentTarget.value)}
            />
            <Button type="submit" disabled={selectionDisabled || !query.trim()}>
              {t("erogamescape.search")}
            </Button>
          </form>
          {(busy || infoLoading || unlinking) && (
            <p role="status" className="text-sm text-muted-foreground">
              {t("erogamescape.loading")}
            </p>
          )}
          {linking && update.vndbWaiting && (
            <p role="status" className="text-sm text-muted-foreground">
              {t("erogamescape.vndbWaiting")}
            </p>
          )}
          {linking && statusError && (
            <p role="alert" className="text-sm text-destructive">
              {t("erogamescape.statusError")}
            </p>
          )}
          {(error || infoError) && (
            <p role="alert" className="text-sm text-destructive">
              {error === "challenge"
                ? t("erogamescape.challengeError")
                : t("erogamescape.operationError", { site: site.name })}
            </p>
          )}
          {infoError && (
            <Button
              type="button"
              variant="outline"
              disabled={infoLoading || unlinking}
              onClick={() => setInfoRetry((value) => value + 1)}
            >
              {t("audio.retry")}
            </Button>
          )}
          {results?.length === 0 && <p className="text-sm">{t("erogamescape.noResults")}</p>}
          {(linked || retainedResult || others.length > 0) && (
            <div className="@container min-h-0 overflow-y-auto">
              <ul className="grid min-w-0 grid-cols-[max-content_max-content_minmax(0,1fr)] gap-x-4 gap-y-2 @max-[400px]:gap-x-1">
                {linked && (
                  <li key={linked.id} className="col-span-3 grid grid-cols-subgrid">
                    <span aria-hidden="true" className="col-span-3 mb-1 text-sm font-medium">
                      {t("erogamescape.linked")}
                    </span>
                    <SearchResultItem
                      site={site}
                      result={linked}
                      linked
                      busy={selectionDisabled}
                      onChoose={(id) => void choose(id)}
                    />
                  </li>
                )}
                {retainedResult && (
                  <li key={retainedResult.id} className="col-span-3 grid grid-cols-subgrid">
                    <SearchResultItem
                      site={site}
                      result={retainedResult}
                      busy={selectionDisabled}
                      onChoose={(id) => void choose(id)}
                    />
                  </li>
                )}
                {others.slice(0, visible).map((result) => (
                  <li key={result.id} className="col-span-3 grid grid-cols-subgrid">
                    <SearchResultItem
                      site={site}
                      result={result}
                      busy={selectionDisabled}
                      onChoose={(id) => void choose(id)}
                    />
                  </li>
                ))}
              </ul>
              {visible < others.length && (
                <Button
                  type="button"
                  variant="outline"
                  className="mt-2"
                  disabled={unlinking}
                  onClick={() => setVisible((count) => count + 100)}
                >
                  {t("erogamescape.showMore")}
                </Button>
              )}
            </div>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            {linked && (
              <GameUnlink
                site={site}
                gameId={gameId}
                linkedId={linked.id}
                title={linked.title}
                disabled={selectionDisabled}
                destructive
                onStart={(id) => {
                  pendingUnlink.current = linked.id === id ? linked : null;
                  infoSequence.current += 1;
                  unlinkingRef.current = true;
                  setUnlinking(true);
                  setError(null);
                }}
                onSettled={(next, failed) => {
                  if (next) {
                    applyInfo(next);
                    onChanged?.();
                  } else {
                    setInfoError(true);
                    setInfoLoading(false);
                  }
                  setError(failed ? "failed" : null);
                  unlinkingRef.current = false;
                  setUnlinking(false);
                }}
              />
            )}
            <Button type="button" variant="outline" disabled={linking || unlinking} onClick={onClose}>
              {t("common.close")}
            </Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
