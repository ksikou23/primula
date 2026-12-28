import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { ChevronLeft, ChevronRight, ChevronUp, Copy, FolderOpen, Trash2, Wallpaper } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { Button } from "@/components/ui/button";
import { ZoomStage } from "@/components/ZoomStage";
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

/**
 * The game's screenshots, or nothing until one has been taken. `showAllAtFirst` lists every one from the start, for a
 * page of its own.
 */
export function ScreenshotGallery({ gameId, showAllAtFirst = false }: { gameId: string; showAllAtFirst?: boolean }) {
  const { t } = useTranslation();
  const [list, setList] = useState<ScreenshotList | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [showAll, setShowAll] = useState(showAllAtFirst);
  const [viewing, setViewing] = useState<string | null>(null);
  const [folderError, setFolderError] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setList(null);
    setShowAll(showAllAtFirst);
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
  }, [gameId, showAllAtFirst]);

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
        {shown.map((screenshot, position) => {
          // The last one shown stands for the rest until they are shown too.
          const more = !showAll && position === shown.length - 1 ? list.screenshots.length - position : 0;
          return (
            <li key={screenshot.path}>
              <ScreenshotThumbnail
                gameId={gameId}
                screenshot={screenshot}
                more={more > 1 ? more : undefined}
                onOpen={() => (more > 1 ? setShowAll(true) : setViewing(screenshot.path))}
              />
            </li>
          );
        })}
      </ul>
      {showAll && !showAllAtFirst && list.screenshots.length > initialCount && (
        <Button type="button" variant="outline" size="sm" onClick={() => setShowAll(false)}>
          <ChevronUp aria-hidden="true" />
          {t("screenshots.showFewer")}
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
  current,
  more,
  onOpen,
}: {
  gameId: string;
  screenshot: Screenshot;
  /** Set in the viewer's strip: whether this is the image shown. */
  current?: boolean;
  /** Set on the last one of a shortened list: how many are not shown, counting this one, which then shows them. */
  more?: number;
  onOpen: () => void;
}) {
  const { t, i18n } = useTranslation();
  const [url, setUrl] = useState(() => cachedThumbnail(screenshot));
  const [failed, setFailed] = useState(false);
  const ref = useRef<HTMLButtonElement>(null);

  // The strip keeps the shown image in view as it changes.
  useEffect(() => {
    if (current) ref.current?.scrollIntoView?.({ block: "nearest", inline: "center" });
  }, [current]);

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
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the path and time identify the screenshot
  }, [gameId, screenshot.path, screenshot.modifiedAt]);

  const takenAt = formatTakenAt(screenshot, i18n.resolvedLanguage ?? i18n.language);
  return (
    <button
      ref={ref}
      type="button"
      onClick={onOpen}
      aria-label={more ? t("screenshots.showMore", { count: more }) : t("screenshots.open", { date: takenAt })}
      aria-current={current || undefined}
      title={more ? undefined : takenAt}
      className={cn(
        "relative block aspect-video w-full overflow-hidden rounded-md border border-border bg-muted outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
        current && "border-primary ring-2 ring-primary",
      )}
    >
      {url ? (
        <img
          src={url}
          alt=""
          className={cn("size-full object-cover", current === false && "opacity-60")}
          draggable={false}
        />
      ) : (
        failed && <span className="text-xs text-muted-foreground">{t("screenshots.thumbnailError")}</span>
      )}
      {more && (
        <span
          aria-hidden="true"
          className="absolute inset-0 flex items-center justify-center bg-black/60 text-xl font-semibold text-white tabular-nums"
        >
          {t("screenshots.moreCount", { count: more })}
        </span>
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
  const [confirming, setConfirming] = useState<"delete" | "wallpaper" | null>(null);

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

  function setWallpaper() {
    setConfirming(null);
    void act(
      () => invoke("set_screenshot_wallpaper", { gameId, path: screenshot.path }),
      "screenshots.wallpaperError",
      "screenshots.wallpaperSet",
    );
  }

  function remove() {
    setConfirming(null);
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
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy}
                onClick={() => setConfirming("wallpaper")}
              >
                <Wallpaper aria-hidden="true" />
                {t("screenshots.wallpaper")}
              </Button>
              <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => setConfirming("delete")}>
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
          <ul
            aria-label={t("screenshots.strip")}
            className="flex shrink-0 gap-2 overflow-x-auto p-1"
            // A mouse wheel scrolls the row sideways.
            onWheel={(event) => {
              if (event.deltaY !== 0 && event.deltaX === 0) event.currentTarget.scrollLeft += event.deltaY;
            }}
          >
            {screenshots.map((item, position) => (
              <li key={item.path} className="w-28 shrink-0">
                <ScreenshotThumbnail
                  gameId={gameId}
                  screenshot={item}
                  current={position === index}
                  onOpen={() => onIndexChange(position)}
                />
              </li>
            ))}
          </ul>
          {/* Zoomed with the wheel, a double click or two fingers, and dragged while zoomed. */}
          <ZoomStage
            key={screenshot.path}
            className="relative flex min-h-0 flex-1 touch-none items-center justify-center overflow-hidden select-none"
            zoomClassName="absolute inset-0 flex origin-top-left items-center justify-center in-data-[zoomed]:cursor-grab in-data-[zoomed]:active:cursor-grabbing [&>img]:max-h-full [&>img]:max-w-full [&>img]:object-contain"
            image={shown?.url ?? null}
            alt={t("screenshots.imageAlt")}
            placeholder={
              readError && (
                <p role="alert" className="text-sm text-destructive">
                  {t("screenshots.readError")}
                </p>
              )
            }
            onSwipe={move}
          >
            {/* Each side's quarter moves, as a small arrow alone is easy to miss. Zoomed, a drag moves the image
                instead. */}
            <button
              type="button"
              className="group absolute inset-y-0 left-0 flex w-1/4 cursor-pointer items-center justify-start outline-none in-data-[zoomed]:pointer-events-none in-data-[zoomed]:invisible disabled:pointer-events-none disabled:opacity-0"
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
              className="group absolute inset-y-0 right-0 flex w-1/4 cursor-pointer items-center justify-end outline-none in-data-[zoomed]:pointer-events-none in-data-[zoomed]:invisible disabled:pointer-events-none disabled:opacity-0"
              disabled={index === screenshots.length - 1}
              onClick={() => move(1)}
              aria-label={t("screenshots.older")}
            >
              <span className={sideArrowClass}>
                <ChevronRight aria-hidden="true" className="size-5" />
              </span>
            </button>
          </ZoomStage>
        </Dialog.Popup>
      </Dialog.Portal>
      {/* Outside the viewer's popup, so that its arrow keys do not move to another image behind the question. */}
      <AlertDialog.Root open={confirming !== null} onOpenChange={(open) => !open && setConfirming(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
          <AlertDialog.Popup className="fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
            <AlertDialog.Title className="text-lg font-semibold">
              {t(confirming === "wallpaper" ? "screenshots.wallpaperConfirmTitle" : "screenshots.deleteConfirmTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t(
                confirming === "wallpaper"
                  ? "screenshots.wallpaperConfirmDescription"
                  : "screenshots.deleteConfirmDescription",
                {
                  date: formatTakenAt(screenshot, i18n.resolvedLanguage ?? i18n.language),
                },
              )}
            </AlertDialog.Description>
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              {confirming === "wallpaper" ? (
                <Button type="button" onClick={setWallpaper}>
                  {t("screenshots.wallpaper")}
                </Button>
              ) : (
                <Button type="button" variant="destructive" onClick={remove}>
                  {t("screenshots.delete")}
                </Button>
              )}
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </Dialog.Root>
  );
}
