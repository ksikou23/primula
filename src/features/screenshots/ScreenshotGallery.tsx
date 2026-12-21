import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Dialog } from "@base-ui/react/dialog";
import { ChevronLeft, ChevronRight, Copy, FolderOpen, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { watchBackendChanges } from "@/lib/backendChanges";
import {
  cachedThumbnail,
  copyImage,
  forgetThumbnail,
  loadThumbnail,
  readScreenshot,
  screenshotErrorKey,
  type Screenshot,
  type ScreenshotList,
} from "./screenshots";

/** How many of the newest screenshots are shown until all are asked for. */
const initialCount = 8;

/** The game's screenshots, or nothing until one has been taken. */
export function ScreenshotGallery({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const [list, setList] = useState<ScreenshotList | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const [viewing, setViewing] = useState<string | null>(null);
  const [folderError, setFolderError] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setList(null);
    setShowAll(false);
    setViewing(null);
    async function load() {
      try {
        const next = await invoke<ScreenshotList>("list_screenshots", { gameId });
        if (!cancelled) {
          setList(next);
          setLoadError(false);
        }
        return true;
      } catch (error) {
        console.error("Failed to list screenshots:", error);
        if (!cancelled) setLoadError(true);
        return false;
      }
    }
    const stop = watchBackendChanges("screenshots-changed", load, { reloadOnFocus: true, retryMs: 5000 });
    return () => {
      cancelled = true;
      stop();
    };
  }, [gameId]);

  if (loadError && !list) {
    return (
      <p role="alert" className="text-sm text-destructive">
        {t("screenshots.loadError")}
      </p>
    );
  }
  if (!list?.folder || list.screenshots.length === 0) return null;
  const shown = showAll ? list.screenshots : list.screenshots.slice(0, initialCount);
  const viewingIndex = list.screenshots.findIndex((screenshot) => screenshot.path === viewing);

  async function openFolder() {
    setFolderError(false);
    try {
      await invoke("open_screenshot_folder", { gameId });
    } catch (error) {
      console.error("Failed to open the screenshot folder:", error);
      setFolderError(true);
    }
  }

  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between gap-4">
        <h2 className="text-lg font-semibold">
          {t("screenshots.title")}
          <span className="ml-2 text-sm font-normal text-muted-foreground tabular-nums">
            {t("screenshots.count", { count: list.screenshots.length })}
          </span>
        </h2>
        <Button type="button" variant="outline" size="sm" onClick={() => void openFolder()}>
          <FolderOpen aria-hidden="true" />
          {t("screenshots.openFolder")}
        </Button>
      </div>
      {folderError && (
        <p role="alert" className="text-sm text-destructive">
          {t("screenshots.openFolderError")}
        </p>
      )}
      <ul className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {shown.map((screenshot) => (
          <li key={screenshot.path}>
            <ScreenshotThumbnail gameId={gameId} screenshot={screenshot} onOpen={() => setViewing(screenshot.path)} />
          </li>
        ))}
      </ul>
      {list.screenshots.length > initialCount && (
        <Button type="button" variant="ghost" size="sm" onClick={() => setShowAll((value) => !value)}>
          {showAll ? t("screenshots.showFewer") : t("screenshots.showAll", { count: list.screenshots.length })}
        </Button>
      )}
      {viewingIndex >= 0 && (
        <ScreenshotViewer
          gameId={gameId}
          screenshots={list.screenshots}
          index={viewingIndex}
          onIndexChange={(index) => setViewing(list.screenshots[index]?.path ?? null)}
          onClose={() => setViewing(null)}
        />
      )}
    </section>
  );
}

const sideArrowClass =
  "flex size-10 items-center justify-center rounded-full border border-border bg-background/80 shadow-sm transition-colors group-hover:bg-muted group-focus-visible:ring-3 group-focus-visible:ring-ring/50";

function formatTakenAt(screenshot: Screenshot, language: string): string {
  return new Date(screenshot.modifiedAt).toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
}

function ScreenshotThumbnail({
  gameId,
  screenshot,
  onOpen,
}: {
  gameId: string;
  screenshot: Screenshot;
  onOpen: () => void;
}) {
  const { t, i18n } = useTranslation();
  const [url, setUrl] = useState(() => cachedThumbnail(screenshot));
  const [failed, setFailed] = useState(false);
  const ref = useRef<HTMLButtonElement>(null);

  // Made only once it comes into view, as a long list would otherwise decode every screenshot at once.
  useEffect(() => {
    const cached = cachedThumbnail(screenshot);
    setUrl(cached);
    setFailed(false);
    const element = ref.current;
    if (cached || !element) return;
    let cancelled = false;
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      loadThumbnail(gameId, screenshot).then(
        (next) => {
          if (!cancelled) setUrl(next);
        },
        (error: unknown) => {
          console.error("Failed to load a screenshot thumbnail:", error);
          if (!cancelled) setFailed(true);
        },
      );
    });
    observer.observe(element);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [gameId, screenshot.path, screenshot.modifiedAt]);

  const takenAt = formatTakenAt(screenshot, i18n.resolvedLanguage ?? i18n.language);
  return (
    <button
      ref={ref}
      type="button"
      onClick={onOpen}
      aria-label={t("screenshots.open", { date: takenAt })}
      title={takenAt}
      className="block aspect-video w-full overflow-hidden rounded-md border border-border bg-muted outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
    >
      {url ? (
        <img src={url} alt="" className="size-full object-cover" draggable={false} />
      ) : (
        failed && <span className="text-xs text-muted-foreground">{t("screenshots.thumbnailError")}</span>
      )}
    </button>
  );
}

function ScreenshotViewer({
  gameId,
  screenshots,
  index,
  onIndexChange,
  onClose,
}: {
  gameId: string;
  screenshots: Screenshot[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  const screenshot = screenshots[index];
  const [image, setImage] = useState<{ path: string; blob: Blob; url: string } | null>(null);
  const [readError, setReadError] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; message: string } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let url: string | undefined;
    setReadError(false);
    setNotice(null);
    readScreenshot(gameId, screenshot.path).then(
      (blob) => {
        if (cancelled) return;
        url = URL.createObjectURL(blob);
        setImage({ path: screenshot.path, blob, url });
      },
      (error: unknown) => {
        console.error("Failed to read a screenshot:", error);
        if (!cancelled) setReadError(true);
      },
    );
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [gameId, screenshot.path, screenshot.modifiedAt]);

  function move(step: number) {
    const next = index + step;
    if (next >= 0 && next < screenshots.length) onIndexChange(next);
  }

  async function act(action: () => Promise<void>, failure: string, success?: string) {
    if (busy) return;
    setBusy(true);
    setNotice(null);
    try {
      await action();
      if (success) setNotice({ ok: true, message: success });
    } catch (error) {
      console.error("Screenshot action failed:", error);
      setNotice({ ok: false, message: screenshotErrorKey(error, failure) });
    } finally {
      setBusy(false);
    }
  }

  function remove() {
    void act(async () => {
      await invoke("delete_screenshot", { gameId, path: screenshot.path });
      forgetThumbnail(screenshot);
      // The list reloads when the backend reports the change; until then the next one is shown.
      if (screenshots.length <= 1) onClose();
      else onIndexChange(index + 1 < screenshots.length ? index + 1 : index - 1);
    }, "screenshots.deleteError");
  }

  const shown = image?.path === screenshot.path ? image : null;
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/80" />
        <Dialog.Popup
          className="fixed inset-4 z-50 flex flex-col gap-3 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg outline-none"
          onKeyDown={(event) => {
            if (event.key === "ArrowLeft") {
              event.preventDefault();
              move(-1);
            } else if (event.key === "ArrowRight") {
              event.preventDefault();
              move(1);
            }
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Dialog.Title className="text-base font-semibold tabular-nums">
              {formatTakenAt(screenshot, i18n.resolvedLanguage ?? i18n.language)}
              <span className="ml-2 text-sm font-normal text-muted-foreground">
                {index + 1} / {screenshots.length}
              </span>
            </Dialog.Title>
            <div className="flex flex-wrap gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={!shown || busy}
                onClick={() =>
                  shown && void act(() => copyImage(shown.blob), "screenshots.copyError", "screenshots.copied")
                }
              >
                <Copy aria-hidden="true" />
                {t("screenshots.copy")}
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy}
                onClick={() =>
                  void act(
                    () => invoke("reveal_screenshot", { gameId, path: screenshot.path }),
                    "screenshots.revealError",
                  )
                }
              >
                <FolderOpen aria-hidden="true" />
                {t("screenshots.reveal")}
              </Button>
              <Button type="button" variant="outline" size="sm" disabled={busy} onClick={remove}>
                <Trash2 aria-hidden="true" />
                {t("screenshots.delete")}
              </Button>
              <Dialog.Close render={<Button type="button" size="sm" />}>{t("common.close")}</Dialog.Close>
            </div>
          </div>
          {notice && (
            <p
              role={notice.ok ? "status" : "alert"}
              className={notice.ok ? "text-sm text-muted-foreground" : "text-sm text-destructive"}
            >
              {t(notice.message)}
            </p>
          )}
          <div className="relative flex min-h-0 flex-1 items-center justify-center">
            {shown ? (
              <img
                src={shown.url}
                alt={t("screenshots.imageAlt")}
                className="max-h-full max-w-full object-contain"
                draggable={false}
              />
            ) : readError ? (
              <p role="alert" className="text-sm text-destructive">
                {t("screenshots.readError")}
              </p>
            ) : null}
            {/* Each side's quarter moves, as a small arrow alone is easy to miss. */}
            <button
              type="button"
              className="group absolute inset-y-0 left-0 flex w-1/4 cursor-pointer items-center justify-start outline-none disabled:pointer-events-none disabled:opacity-0"
              disabled={index === 0}
              onClick={() => move(-1)}
              aria-label={t("screenshots.newer")}
            >
              <span className={sideArrowClass}>
                <ChevronLeft aria-hidden="true" className="size-5" />
              </span>
            </button>
            <button
              type="button"
              className="group absolute inset-y-0 right-0 flex w-1/4 cursor-pointer items-center justify-end outline-none disabled:pointer-events-none disabled:opacity-0"
              disabled={index === screenshots.length - 1}
              onClick={() => move(1)}
              aria-label={t("screenshots.older")}
            >
              <span className={sideArrowClass}>
                <ChevronRight aria-hidden="true" className="size-5" />
              </span>
            </button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
