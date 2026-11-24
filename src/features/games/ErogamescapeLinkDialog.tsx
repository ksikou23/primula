import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { displaySearchResults, linkedMetadataChanged, type LinkInfo, type SearchResult } from "./erogamescapeResults";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

function SearchResultItem({ result, linked, busy, onChoose }: {
  result: SearchResult;
  linked?: boolean;
  busy: boolean;
  onChoose: (id: number) => void;
}) {
  const { t } = useTranslation();
  const titleRef = useRef<HTMLSpanElement>(null);
  const brandRef = useRef<HTMLSpanElement>(null);
  const [truncated, setTruncated] = useState({ title: false, brand: false });

  return (
    <Tooltip open={truncated.title || truncated.brand} onOpenChange={(open) => {
      const title = titleRef.current;
      const brand = brandRef.current;
      setTruncated({
        title: open && title !== null && title.scrollHeight > title.clientHeight,
        brand: open && brand !== null && brand.scrollWidth > brand.clientWidth,
      });
    }}>
      <TooltipTrigger render={
        <button type="button" disabled={busy} onClick={() => onChoose(result.id)} className={`col-span-3 grid w-full grid-cols-subgrid rounded-lg border p-3 text-left hover:bg-muted disabled:opacity-50 ${linked ? "border-foreground/60" : "border-border"}`}>
          <span ref={titleRef} className="col-span-3 line-clamp-2 break-words font-medium">{result.title}</span>
          {linked && <span className="sr-only">{t("erogamescape.linked")}</span>}
          <span className="col-span-3 grid grid-cols-subgrid text-sm text-muted-foreground">
            {result.brand && <span ref={brandRef} className="col-start-1 min-w-0 truncate @max-[400px]:col-span-3">{result.brand}</span>}
            {(result.releaseDate || result.label) && (
              <>
                <span className="col-start-2 whitespace-nowrap">{result.releaseDate}</span>
                <span className="col-start-3 min-w-0 break-words">{result.label}</span>
              </>
            )}
          </span>
        </button>
      } />
      <TooltipContent positionerClassName="z-[60]">
        <span className="flex min-w-0 flex-col gap-1 break-words">
          {truncated.title && <span>{result.title}</span>}
          {truncated.brand && <span>{result.brand}</span>}
        </span>
      </TooltipContent>
    </Tooltip>
  );
}

export function ErogamescapeLinkDialog({ gameId, onClose, onChanged }: {
  gameId: string;
  onClose: () => void;
  onChanged?: () => void;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [query, setQuery] = useState("");
  const [info, setInfo] = useState<LinkInfo | null>(null);
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [visible, setVisible] = useState(100);
  const [busy, setBusy] = useState(true);
  const [linking, setLinking] = useState(false);
  const [error, setError] = useState(false);
  const [infoError, setInfoError] = useState(false);
  const [infoLoading, setInfoLoading] = useState(true);
  const [infoRetry, setInfoRetry] = useState(0);
  const [preferSaved, setPreferSaved] = useState(false);
  const sequence = useRef(0);
  const initializedGame = useRef<string | null>(null);
  const previousInfo = useRef<LinkInfo | null>(null);
  const { linked, others } = displaySearchResults(info, results, t("erogamescape.unknownType"), preferSaved);
  const selectionDisabled = busy || infoLoading || infoError || info === null;

  async function search(value: string) {
    const request = ++sequence.current;
    setBusy(true);
    setError(false);
    setResults(null);
    setVisible(100);
    setPreferSaved(false);
    try {
      const found = await invoke<SearchResult[]>("search_erogamescape", { query: value });
      if (request === sequence.current) setResults(found);
    } catch (reason) {
      console.error("ErogameScape search failed:", reason);
      if (request === sequence.current) setError(true);
    } finally {
      if (request === sequence.current) setBusy(false);
    }
  }

  useEffect(() => {
    initializedGame.current = null;
    previousInfo.current = null;
    setInfo(null);
    setQuery("");
    setResults(null);
    setVisible(100);
    setBusy(true);
    setInfoLoading(true);
    setInfoError(false);
    setError(false);
    setPreferSaved(false);
    return () => { sequence.current += 1; };
  }, [gameId]);

  useEffect(() => {
    let active = true;
    setInfoLoading(true);
    function failInfo(reason: unknown) {
      if (!active) return;
      console.error("Failed to load ErogameScape link:", reason);
      setInfoError(true);
      setInfoLoading(false);
      if (initializedGame.current !== gameId) setBusy(false);
    }
    const timer = window.setTimeout(() => {
      failInfo(new Error("ErogameScape link request timed out"));
      active = false;
    }, 10_000);
    invoke<LinkInfo>("get_erogamescape_link", { gameId }).then((next) => {
      if (!active) return;
      window.clearTimeout(timer);
      if (previousInfo.current && linkedMetadataChanged(previousInfo.current, next)) setPreferSaved(true);
      previousInfo.current = next;
      setInfo(next);
      setInfoError(false);
      setInfoLoading(false);
      if (initializedGame.current !== gameId) {
        initializedGame.current = gameId;
        setQuery(next.searchTitle);
        if (next.searchTitle.trim()) void search(next.searchTitle);
        else setBusy(false);
      }
    }).catch((reason: unknown) => {
      window.clearTimeout(timer);
      failInfo(reason);
    });
    return () => { active = false; window.clearTimeout(timer); };
  }, [gameId, infoRetry, titleChanges.initialized, titleChanges.revision]);

  async function choose(id: number) {
    if (selectionDisabled) return;
    if (id === info?.linkedId) {
      onClose();
      return;
    }
    setBusy(true);
    setLinking(true);
    setError(false);
    try {
      await trackErogamescapeOperation(() => invoke("link_erogamescape", { gameId, id }));
      onChanged?.();
      onClose();
    } catch (reason) {
      console.error("Failed to link ErogameScape:", reason);
      setError(true);
      setBusy(false);
      setLinking(false);
    }
  }

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !linking) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("erogamescape.linkTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">{t("erogamescape.linkDescription")}</Dialog.Description>
          <form className="flex gap-2" onSubmit={(event) => { event.preventDefault(); if (!selectionDisabled && query.trim()) void search(query); }}>
            <Input aria-label={t("erogamescape.searchTitle")} value={query} disabled={selectionDisabled} onChange={(event) => setQuery(event.currentTarget.value)} />
            <Button type="submit" disabled={selectionDisabled || !query.trim()}>{t("erogamescape.search")}</Button>
          </form>
          {(busy || infoLoading) && <p role="status" className="text-sm text-muted-foreground">{t("erogamescape.loading")}</p>}
          {(error || infoError) && <p role="alert" className="text-sm text-destructive">{t("erogamescape.operationError")}</p>}
          {infoError && <Button type="button" variant="outline" disabled={infoLoading} onClick={() => setInfoRetry((value) => value + 1)}>{t("audio.retry")}</Button>}
          {results?.length === 0 && <p className="text-sm">{t("erogamescape.noResults")}</p>}
          {(linked || others.length > 0) && (
            <div className="@container min-h-0 overflow-y-auto">
              <ul className="grid min-w-0 grid-cols-[minmax(0,1fr)_max-content_minmax(0,max-content)] gap-x-4 gap-y-2">
                {linked && (
                  <li key={linked.id} className="col-span-3 grid grid-cols-subgrid">
                    <span aria-hidden="true" className="col-span-3 mb-1 text-sm font-medium">{t("erogamescape.linked")}</span>
                    <SearchResultItem result={linked} linked busy={selectionDisabled} onChoose={(id) => void choose(id)} />
                  </li>
                )}
                {others.slice(0, visible).map((result) => (
                  <li key={result.id} className="col-span-3 grid grid-cols-subgrid">
                    <SearchResultItem result={result} busy={selectionDisabled} onChoose={(id) => void choose(id)} />
                  </li>
                ))}
              </ul>
              {visible < others.length && <Button type="button" variant="outline" className="mt-2" onClick={() => setVisible((count) => count + 100)}>{t("erogamescape.showMore")}</Button>}
            </div>
          )}
          <div className="flex justify-end">
            <Button type="button" variant="outline" disabled={linking} onClick={onClose}>{t("common.close")}</Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
