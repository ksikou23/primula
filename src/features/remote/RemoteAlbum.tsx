import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, ChevronLeft, ChevronRight, Download, Monitor, Share } from "lucide-react";
import type { AlbumGame } from "./RemoteGames";
import { ZoomStage } from "../../components/ZoomStage";

type RemoteRequest = (path: string, body: object) => Promise<unknown>;
/** The game whose screenshots are shown. */
export type AlbumTarget = { gameId: string; title: string | null };
type Shot = { name: string; modifiedAt: number };
type Saved = { url: string; file: File };

function shotList(value: unknown): Shot[] {
  if (!value || typeof value !== "object" || !("screenshots" in value) || !Array.isArray(value.screenshots)) {
    throw new Error("Invalid screenshot list");
  }
  return value.screenshots.map((shot: unknown) => {
    if (
      !shot ||
      typeof shot !== "object" ||
      !("name" in shot) ||
      typeof shot.name !== "string" ||
      !("modifiedAt" in shot) ||
      typeof shot.modifiedAt !== "number"
    ) {
      throw new Error("Invalid screenshot list");
    }
    return { name: shot.name, modifiedAt: shot.modifiedAt };
  });
}

function jpegImage(value: unknown): string {
  if (
    !value ||
    typeof value !== "object" ||
    !("image" in value) ||
    typeof value.image !== "string" ||
    !value.image.startsWith("data:image/jpeg;base64,")
  ) {
    throw new Error("Invalid screenshot image");
  }
  return value.image;
}

function filePart(value: unknown): { bytes: Uint8Array<ArrayBuffer>; size: number } {
  if (
    !value ||
    typeof value !== "object" ||
    !("data" in value) ||
    typeof value.data !== "string" ||
    !("size" in value) ||
    typeof value.size !== "number"
  ) {
    throw new Error("Invalid screenshot file");
  }
  return { bytes: Uint8Array.from(atob(value.data), (char) => char.charCodeAt(0)), size: value.size };
}

function mimeType(name: string): string {
  const extension = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  if (extension === "jpg" || extension === "jpeg") return "image/jpeg";
  if (extension === "webp") return "image/webp";
  return "image/png";
}

/** Thumbnails already loaded, kept while the page is open as each one costs the PC a decode. */
const thumbnails = new Map<string, string>();
const loadingThumbnails = new Map<string, Promise<string>>();
const thumbnailKey = (gameId: string, shot: Shot) => `${gameId}\n${shot.name}\n${shot.modifiedAt}`;

/**
 * The images for the viewer, the last few kept so that going back and forth shows them at once. `data` is set once
 * the image has come.
 */
const previews = new Map<string, { loading: Promise<string>; data?: string }>();
const PREVIEWS_KEPT = 12;

function loadPreview(request: RemoteRequest, gameId: string, shot: Shot) {
  const key = thumbnailKey(gameId, shot);
  let entry = previews.get(key);
  if (entry) {
    // Used again, so kept the longest.
    previews.delete(key);
  } else {
    const loading = request("/api/games/screenshots/image", { gameId, name: shot.name, preview: true }).then(jpegImage);
    const added: { loading: Promise<string>; data?: string } = { loading };
    loading.then(
      (data) => {
        added.data = data;
      },
      () => {
        if (previews.get(key) === added) previews.delete(key);
      },
    );
    entry = added;
  }
  previews.set(key, entry);
  for (const old of previews.keys()) {
    if (previews.size <= PREVIEWS_KEPT) break;
    previews.delete(old);
  }
  return entry;
}

/** The PC answers the remote one request at a time, so thumbnails are asked for one after another. */
let thumbnailQueue: Promise<unknown> = Promise.resolve();
function queued<T>(task: () => Promise<T>): Promise<T> {
  const next = thumbnailQueue.then(task, task);
  thumbnailQueue = next.catch(() => undefined);
  return next;
}

/** The message for a failed request, or none when the app is already leaving for the lock or pairing screen. */
function failure(reason: unknown, fallback: string): string | null {
  const code = reason instanceof Error ? reason.message : "";
  if (code === "unauthorized") return null;
  console.error("Album request failed:", reason);
  if (code === "not_found") return "remote.album.notFound";
  if (code === "unknown_outcome") return "remote.album.noAnswer";
  return fallback;
}

/**
 * The PCs' screenshots: the games that have any, then one game's screenshots and each one on its own. Opened for a
 * game, it shows that game's alone.
 */
export function RemoteAlbum({
  open,
  games,
  target,
  request,
  onClose,
}: {
  open: boolean;
  games: AlbumGame[];
  target: AlbumTarget | null;
  request: RemoteRequest;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [chosen, setChosen] = useState<AlbumTarget | null>(null);
  useEffect(() => setChosen(null), [open, target]);
  const game = target ?? chosen;
  // The caller's function changes on every render, which would otherwise ask for everything again.
  const latestRequest = useRef(request);
  latestRequest.current = request;
  const stableRequest = useCallback<RemoteRequest>((path, body) => latestRequest.current(path, body), []);

  return (
    <section
      className="remote-settings remote-album"
      hidden={!open}
      aria-labelledby="remote-album-title"
      // The images shown are JPEG copies, so saving one through the browser's menu or by dragging it would not give the
      // original; the download button does.
      onContextMenu={(event) => {
        if (event.target instanceof HTMLImageElement) event.preventDefault();
      }}
      onDragStart={(event) => {
        if (event.target instanceof HTMLImageElement) event.preventDefault();
      }}
    >
      <div className="remote-settings-header">
        <button
          type="button"
          className="remote-icon-button"
          onClick={() => (target || !chosen ? onClose() : setChosen(null))}
          aria-label={t(target || !chosen ? "remote.album.close" : "remote.album.backToGames")}
          title={t(target || !chosen ? "remote.album.close" : "remote.album.backToGames")}
        >
          <ArrowLeft aria-hidden="true" />
        </button>
        <h2 id="remote-album-title">{game ? game.title || t("remote.untitledGame") : t("remote.album.title")}</h2>
      </div>
      {open &&
        (game ? (
          <AlbumShots key={game.gameId} gameId={game.gameId} request={stableRequest} />
        ) : games.length === 0 ? (
          <p>{t("remote.album.noGames")}</p>
        ) : (
          <ul className="remote-game-grid">
            {games.map((item) => {
              const title = item.title || t("remote.untitledGame");
              return (
                <li key={item.gameId} className="remote-game-card">
                  <button
                    type="button"
                    className="remote-game-cover"
                    onClick={() => setChosen({ gameId: item.gameId, title: item.title })}
                    aria-label={t("remote.album.openGame", { title })}
                  >
                    {item.image ? (
                      <img src={item.image} alt="" loading="lazy" className="remote-thumbnail-cover" />
                    ) : (
                      <span className="remote-game-placeholder" aria-hidden="true">
                        {Array.from(title)[0]}
                      </span>
                    )}
                    {item.pcName && (
                      <span className="remote-game-badge remote-game-pc">
                        <Monitor aria-hidden="true" />
                        <span>{item.pcName}</span>
                      </span>
                    )}
                  </button>
                  <div className="remote-game-title">{title}</div>
                  <div className="remote-album-count">{t("screenshots.count", { count: item.count })}</div>
                </li>
              );
            })}
          </ul>
        ))}
    </section>
  );
}

function AlbumShots({ gameId, request }: { gameId: string; request: RemoteRequest }) {
  const { t } = useTranslation();
  const [shots, setShots] = useState<Shot[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [viewing, setViewing] = useState<number | null>(null);

  useEffect(() => {
    let cancelled = false;
    request("/api/games/screenshots", { gameId })
      .then((value) => {
        if (!cancelled) setShots(shotList(value));
      })
      .catch((reason: unknown) => {
        if (!cancelled) setError(failure(reason, "remote.album.loadError"));
      });
    return () => {
      cancelled = true;
    };
  }, [gameId, request]);

  if (error) return <p role="alert">{t(error)}</p>;
  if (!shots) return <p role="status">{t("remote.album.loading")}</p>;
  if (shots.length === 0) return <p>{t("remote.album.empty")}</p>;
  return (
    <>
      <AlbumGrid>
        {shots.map((shot, index) => (
          <li key={shot.name}>
            <AlbumThumbnail gameId={gameId} shot={shot} request={request} onOpen={() => setViewing(index)} />
          </li>
        ))}
      </AlbumGrid>
      {viewing !== null && shots[viewing] && (
        <AlbumViewer
          gameId={gameId}
          shots={shots}
          index={viewing}
          request={request}
          onIndexChange={setViewing}
          onClose={() => setViewing(null)}
        />
      )}
    </>
  );
}

const COLUMNS_STORAGE_KEY = "primula.remote.albumColumns";
const MAX_COLUMNS = 8;
/**
 * The widest an image may be shown, in CSS pixels. The thumbnails are 320 pixels across, and grow coarse past this:
 * about one to a row on a phone held upright, two held sideways and three on a tablet held sideways.
 */
const MAX_IMAGE_WIDTH = 400;
/** The narrowest an image may be shown, in CSS pixels: about four to a row on a phone held upright. */
const MIN_IMAGE_WIDTH = 80;
/** The space between the images, as `.remote-album-grid` sets it. */
const IMAGE_GAP = 8;

/**
 * The columns a list `width` across may have, keeping each image between `MIN_IMAGE_WIDTH` and `MAX_IMAGE_WIDTH`. A
 * list not laid out yet has no width, and is not limited.
 */
function columnRange(width: number): { fewest: number; most: number } {
  if (width <= 0) return { fewest: 1, most: MAX_COLUMNS };
  const most = Math.min(Math.max(Math.floor((width + IMAGE_GAP) / (MIN_IMAGE_WIDTH + IMAGE_GAP)), 1), MAX_COLUMNS);
  const fewest = Math.min(Math.ceil((width + IMAGE_GAP) / (MAX_IMAGE_WIDTH + IMAGE_GAP)), most);
  return { fewest, most };
}

function limitColumns(columns: number, width: number): number {
  const { fewest, most } = columnRange(width);
  return Math.min(Math.max(columns, fewest), most);
}
/** How far two fingers must spread or close, as a ratio of their distance, to change the columns by one. */
const PINCH_STEP = 1.25;
/** How much Ctrl and the wheel, or a touchpad's pinch, must add up to change the columns by one. */
const WHEEL_STEP = 50;

function loadColumns(): number | null {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(COLUMNS_STORAGE_KEY) ?? "null");
    if (typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= MAX_COLUMNS) return value;
  } catch (reason) {
    console.error("Failed to read the remote album's columns:", reason);
  }
  return null;
}

function saveColumns(columns: number) {
  try {
    localStorage.setItem(COLUMNS_STORAGE_KEY, JSON.stringify(columns));
  } catch (reason) {
    console.error("Failed to save the remote album's columns:", reason);
  }
}

/**
 * The list of screenshots, which two fingers, or Ctrl and the wheel, make larger and fewer to a row or smaller and
 * more. Until then the screen's width decides how many fit. The image under the fingers stays where it was. It works
 * anywhere on the page but the viewer, which zooms its image instead, as the page itself would otherwise zoom below a
 * short list.
 */
function AlbumGrid({ children }: { children: ReactNode }) {
  const [chosen, setChosen] = useState(loadColumns);
  const [width, setWidth] = useState(0);
  const grid = useRef<HTMLUListElement>(null);
  // Turning the screen can make the chosen columns too few or too many for its new width.
  const columns = chosen === null ? null : limitColumns(chosen, width);
  const shownColumns = useRef(columns);
  shownColumns.current = columns;

  useEffect(() => {
    const element = grid.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => setWidth(entries[0].contentRect.width));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const anchor = useRef<{ index: number; top: number } | null>(null);

  useEffect(() => {
    const inViewer = (event: Event) =>
      event.target instanceof Element && event.target.closest(".remote-album-viewer") !== null;

    function change(step: number, x: number, y: number) {
      const list = grid.current;
      if (!list) return;
      // Until set, as many as the width fits, which the browser gives as one length each.
      const from =
        shownColumns.current ??
        (getComputedStyle(list)
          .gridTemplateColumns.split(" ")
          .filter((part) => part.endsWith("px")).length ||
          2);
      const next = limitColumns(from + step, list.clientWidth);
      if (next === from) return;
      const item = document.elementFromPoint?.(x, y)?.closest("li");
      anchor.current =
        item && item.parentElement === list
          ? { index: [...list.children].indexOf(item), top: item.getBoundingClientRect().top }
          : null;
      shownColumns.current = next;
      setChosen(next);
      saveColumns(next);
    }

    let pinchDistance: number | null = null;
    const distance = (touches: TouchList) =>
      Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
    function touchStart(event: TouchEvent) {
      pinchDistance = event.touches.length === 2 && !inViewer(event) ? distance(event.touches) : null;
    }
    function touchMove(event: TouchEvent) {
      if (event.touches.length !== 2 || pinchDistance === null) return;
      if (event.cancelable) event.preventDefault();
      const now = distance(event.touches);
      const ratio = now / Math.max(pinchDistance, 1);
      if (ratio < PINCH_STEP && ratio > 1 / PINCH_STEP) return;
      pinchDistance = now;
      const [a, b] = [event.touches[0], event.touches[1]];
      change(ratio > 1 ? -1 : 1, (a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2);
    }
    function touchEnd(event: TouchEvent) {
      if (event.touches.length < 2) pinchDistance = null;
    }

    let wheelSum = 0;
    function wheel(event: WheelEvent) {
      // Without Ctrl the wheel scrolls. A touchpad's pinch comes as the wheel with Ctrl.
      if (!event.ctrlKey || inViewer(event)) return;
      event.preventDefault();
      wheelSum += event.deltaY;
      if (Math.abs(wheelSum) < WHEEL_STEP) return;
      change(wheelSum > 0 ? 1 : -1, event.clientX, event.clientY);
      wheelSum = 0;
    }

    // The browser would zoom the page as soon as a finger that began scrolling is joined by another, before the
    // touches can be held back; touch-action on the root keeps it from zooming anywhere below.
    const root = document.documentElement;
    const touchAction = root.style.touchAction;
    root.style.touchAction = "pan-x pan-y";
    // Safari zooms the page with its own gesture events, which touch-action does not stop.
    const keepPage = (event: Event) => event.preventDefault();
    document.addEventListener("touchstart", touchStart, { passive: true });
    document.addEventListener("touchmove", touchMove, { passive: false });
    document.addEventListener("touchend", touchEnd);
    document.addEventListener("touchcancel", touchEnd);
    document.addEventListener("wheel", wheel, { passive: false });
    document.addEventListener("gesturestart", keepPage);
    document.addEventListener("gesturechange", keepPage);
    return () => {
      root.style.touchAction = touchAction;
      document.removeEventListener("touchstart", touchStart);
      document.removeEventListener("touchmove", touchMove);
      document.removeEventListener("touchend", touchEnd);
      document.removeEventListener("touchcancel", touchEnd);
      document.removeEventListener("wheel", wheel);
      document.removeEventListener("gesturestart", keepPage);
      document.removeEventListener("gesturechange", keepPage);
    };
  }, []);

  // The image that was under the fingers is put back at the same height.
  useLayoutEffect(() => {
    const kept = anchor.current;
    anchor.current = null;
    const item = kept && grid.current?.children[kept.index];
    if (item) window.scrollBy(0, item.getBoundingClientRect().top - kept.top);
  }, [columns]);

  return (
    <ul
      ref={grid}
      className="remote-album-grid"
      data-columns={columns ?? undefined}
      style={columns ? ({ "--album-columns": columns } as CSSProperties) : undefined}
    >
      {children}
    </ul>
  );
}

function formatTakenAt(shot: Shot, language: string): string {
  return new Date(shot.modifiedAt).toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
}

/** The list and the strip over an opened image show the same thumbnails, which are asked for once. */
function loadThumbnail(key: string, load: () => Promise<string>): Promise<string> {
  let loading = loadingThumbnails.get(key);
  if (!loading) {
    loading = queued(load).then((data) => {
      thumbnails.set(key, data);
      return data;
    });
    loading.catch(() => loadingThumbnails.delete(key));
    loadingThumbnails.set(key, loading);
  }
  return loading;
}

function AlbumThumbnail({
  gameId,
  shot,
  request,
  current = false,
  onOpen,
}: {
  gameId: string;
  shot: Shot;
  request: RemoteRequest;
  /** Marks the image shown in the strip over it. */
  current?: boolean;
  onOpen: () => void;
}) {
  const { t, i18n } = useTranslation();
  const key = thumbnailKey(gameId, shot);
  const [image, setImage] = useState(() => thumbnails.get(key) ?? null);
  const [failed, setFailed] = useState(false);
  const button = useRef<HTMLButtonElement>(null);

  // Asked for once it comes into view, as each one costs the PC a decode of the whole screenshot.
  useEffect(() => {
    const element = button.current;
    if (thumbnails.has(key) || !element) return;
    let cancelled = false;
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      loadThumbnail(key, () =>
        request("/api/games/screenshots/image", { gameId, name: shot.name, preview: false }).then(jpegImage),
      ).then(
        (data) => {
          if (!cancelled) setImage(data);
        },
        (reason: unknown) => {
          failure(reason, "");
          if (!cancelled) setFailed(true);
        },
      );
    });
    observer.observe(element);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [gameId, key, request, shot.name]);

  // The strip keeps the shown image in view as it changes.
  useEffect(() => {
    if (current) button.current?.scrollIntoView?.({ block: "nearest", inline: "center" });
  }, [current]);

  const takenAt = formatTakenAt(shot, i18n.resolvedLanguage ?? i18n.language);
  return (
    <button
      ref={button}
      type="button"
      className="remote-album-thumbnail"
      onClick={onOpen}
      aria-label={t("screenshots.open", { date: takenAt })}
      aria-current={current || undefined}
      title={takenAt}
    >
      {image ? <img src={image} alt="" /> : failed && <span>{t("screenshots.thumbnailError")}</span>}
    </button>
  );
}

function AlbumViewer({
  gameId,
  shots,
  index,
  request,
  onIndexChange,
  onClose,
}: {
  gameId: string;
  shots: Shot[];
  index: number;
  request: RemoteRequest;
  onIndexChange: (index: number) => void;
  onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  const shot = shots[index];
  const [image, setImage] = useState<{ name: string; data: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<number | null>(null);
  const [saved, setSaved] = useState<Saved | null>(null);
  // With a mouse the file is downloaded at once: a PC's browser can share files too, but its share sheet cannot save
  // them.
  const mouse = useRef(window.matchMedia?.("(pointer: fine)").matches ?? false);
  const canShare = useRef(!mouse.current && typeof navigator.canShare === "function");
  const dialog = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    element.focus();
    // Safari zooms the page with its own gesture events, which touch-action does not stop.
    const keepPage = (event: Event) => event.preventDefault();
    element.addEventListener("gesturestart", keepPage);
    element.addEventListener("gesturechange", keepPage);
    return () => {
      element.removeEventListener("gesturestart", keepPage);
      element.removeEventListener("gesturechange", keepPage);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    setSaving(null);
    setSaved(null);
    loadPreview(request, gameId, shot)
      .loading.then(async (data) => {
        if (cancelled) return;
        setImage({ name: shot.name, data });
        // The two images on either side, nearest first, are asked for next, one at a time, as the PC answers one
        // request at a time and the next image to show must not wait behind them.
        for (const near of [shots[index + 1], shots[index - 1], shots[index + 2], shots[index - 2]]) {
          if (cancelled) return;
          if (near) await loadPreview(request, gameId, near).loading.catch(() => undefined);
        }
      })
      .catch((reason: unknown) => {
        if (!cancelled) setError(failure(reason, "remote.album.readError"));
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the name and time identify the shot; a reloaded list keeps it
  }, [gameId, request, shot.name, shot.modifiedAt]);

  useEffect(() => {
    if (!saved) return;
    return () => URL.revokeObjectURL(saved.url);
  }, [saved]);

  function move(step: number) {
    const next = index + step;
    if (next >= 0 && next < shots.length) onIndexChange(next);
  }

  // The file comes in parts, and is offered once whole: sharing needs a fresh tap, which the wait would use up.
  async function fetchOriginal() {
    const name = shot.name;
    setError(null);
    setSaving(0);
    try {
      const parts: Uint8Array<ArrayBuffer>[] = [];
      let offset = 0;
      let size: number | null = null;
      do {
        const part = filePart(await request("/api/games/screenshots/file", { gameId, name, offset }));
        if ((size !== null && part.size !== size) || (part.bytes.length === 0 && offset < part.size)) {
          throw new Error("changed");
        }
        size = part.size;
        parts.push(part.bytes);
        offset += part.bytes.length;
        setSaving(size === 0 ? 1 : offset / size);
      } while (offset < size);
      const file = new File(parts, name, { type: mimeType(name) });
      const url = URL.createObjectURL(file);
      setSaved({ url, file });
      if (mouse.current) {
        const link = document.createElement("a");
        link.href = url;
        link.download = name;
        link.click();
      }
    } catch (reason) {
      const message = failure(reason, "remote.album.saveError");
      if (message) setError(message);
    } finally {
      setSaving(null);
    }
  }

  async function share(file: File) {
    try {
      await navigator.share({ files: [file] });
    } catch (reason) {
      // Closing the share sheet is not a failure.
      if (reason instanceof DOMException && reason.name === "AbortError") return;
      console.error("Failed to share a screenshot:", reason);
      setError("remote.album.saveError");
    }
  }

  const shown = image?.name === shot.name ? image.data : (previews.get(thumbnailKey(gameId, shot))?.data ?? null);
  const shareable = saved && canShare.current && navigator.canShare({ files: [saved.file] });
  return (
    <div
      className="remote-album-viewer"
      role="dialog"
      aria-modal="true"
      aria-label={formatTakenAt(shot, i18n.resolvedLanguage ?? i18n.language)}
      tabIndex={-1}
      ref={dialog}
      onKeyDown={(event) => {
        if (event.key === "ArrowLeft") move(-1);
        else if (event.key === "ArrowRight") move(1);
        else if (event.key === "Escape") onClose();
      }}
    >
      <div className="remote-album-viewer-bar">
        {/* At the top left, where the other pages go back. */}
        <button
          type="button"
          className="remote-icon-button"
          onClick={onClose}
          aria-label={t("remote.album.closeImage")}
          title={t("remote.album.closeImage")}
        >
          <ArrowLeft aria-hidden="true" />
        </button>
        <p>
          {formatTakenAt(shot, i18n.resolvedLanguage ?? i18n.language)}
          <span className="remote-album-position">
            {index + 1} / {shots.length}
          </span>
        </p>
        {saved ? (
          shareable ? (
            <button type="button" onClick={() => void share(saved.file)}>
              <Share aria-hidden="true" />
              {t("remote.album.share")}
            </button>
          ) : (
            <a className="remote-album-download" href={saved.url} download={saved.file.name}>
              <Download aria-hidden="true" />
              {t("remote.album.download")}
            </a>
          )
        ) : (
          <button type="button" disabled={saving !== null} onClick={() => void fetchOriginal()}>
            <Download aria-hidden="true" />
            {saving !== null
              ? t("remote.album.saving", { percent: Math.floor(saving * 100) })
              : t(mouse.current ? "remote.album.download" : "remote.album.save")}
          </button>
        )}
      </div>
      {error && (
        <p role="alert" className="remote-album-error">
          {t(error)}
        </p>
      )}
      <ul
        className="remote-album-strip"
        aria-label={t("remote.album.strip")}
        // A mouse wheel scrolls the row sideways.
        onWheel={(event) => {
          if (event.deltaY !== 0 && event.deltaX === 0) event.currentTarget.scrollLeft += event.deltaY;
        }}
      >
        {shots.map((item, position) => (
          <li key={item.name}>
            <AlbumThumbnail
              gameId={gameId}
              shot={item}
              request={request}
              current={position === index}
              onOpen={() => onIndexChange(position)}
            />
          </li>
        ))}
      </ul>
      <ZoomStage
        key={shot.name}
        className="remote-album-stage"
        zoomClassName="remote-album-zoom"
        image={shown}
        alt={t("screenshots.imageAlt")}
        placeholder={!error && <p role="status">{t("remote.album.loading")}</p>}
        onSwipe={move}
      >
        {/* Each side's quarter moves, as a small arrow alone is hard to hit on a phone. Zoomed, a drag moves the
            image instead. */}
        <button
          type="button"
          className="remote-album-side remote-album-side-left"
          disabled={index === 0}
          onClick={() => move(-1)}
          aria-label={t("screenshots.newer")}
        >
          <span>
            <ChevronLeft aria-hidden="true" />
          </span>
        </button>
        <button
          type="button"
          className="remote-album-side remote-album-side-right"
          disabled={index === shots.length - 1}
          onClick={() => move(1)}
          aria-label={t("screenshots.older")}
        >
          <span>
            <ChevronRight aria-hidden="true" />
          </span>
        </button>
      </ZoomStage>
    </div>
  );
}
