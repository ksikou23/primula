import { useCallback, useEffect, useRef, useState, type PointerEvent, type ReactNode, type WheelEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, ChevronLeft, ChevronRight, Download, Monitor, Share, X } from "lucide-react";
import type { AlbumGame } from "./RemoteGames";
import { TAP_SCALE, UNZOOMED, pan, pinch, zoomAt, type Point, type Size, type ZoomView } from "./albumZoom";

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
    <section className="remote-settings remote-album" hidden={!open} aria-labelledby="remote-album-title">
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
      <ul className="remote-album-grid">
        {shots.map((shot, index) => (
          <li key={shot.name}>
            <AlbumThumbnail gameId={gameId} shot={shot} request={request} onOpen={() => setViewing(index)} />
          </li>
        ))}
      </ul>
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
  const canShare = useRef(typeof navigator.canShare === "function");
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
      setSaved({ url: URL.createObjectURL(file), file });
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
            {saving === null ? t("remote.album.save") : t("remote.album.saving", { percent: Math.floor(saving * 100) })}
          </button>
        )}
        <button
          type="button"
          className="remote-icon-button"
          onClick={onClose}
          aria-label={t("remote.album.closeImage")}
          title={t("remote.album.closeImage")}
        >
          <X aria-hidden="true" />
        </button>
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

const DOUBLE_TAP_MS = 300;
/** How far a finger may move before a tap becomes a drag. */
const TAP_SLOP = 10;
/** How far a finger must move sideways to show the next image while the image is not zoomed. */
const SWIPE_DISTANCE = 50;

function middleOf(a: Point, b: Point): Point {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
}

function distanceOf(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

/**
 * The image, zoomed with two fingers, the wheel or a double tap and dragged while zoomed, or swiped to the next one
 * while not. The browser's own zoom is kept out, as it zooms the whole page from its corner, where the image cannot be
 * reached. `children` are shown over the image until it is zoomed. They are hidden rather than removed then: a finger
 * that went down on one would otherwise never be seen to lift, and would turn the next drag into a pinch.
 */
function ZoomStage({
  image,
  alt,
  placeholder,
  onSwipe,
  children,
}: {
  image: string | null;
  alt: string;
  placeholder: ReactNode;
  /** A swipe of the whole image: 1 toward the left, -1 toward the right. */
  onSwipe: (step: number) => void;
  children: ReactNode;
}) {
  const stage = useRef<HTMLDivElement>(null);
  const swipeStart = useRef<Point | null>(null);
  const [view, setView] = useState(UNZOOMED);
  const current = useRef(view);
  const pointers = useRef(new Map<number, Point>());
  const gesture = useRef<{ view: ZoomView; points: Point[] }>({ view: UNZOOMED, points: [] });
  const moved = useRef(false);
  const lastTap = useRef<{ time: number; point: Point } | null>(null);
  // A drag or pinch that ends on a side's button is not a press of it.
  const swallowClick = useRef(false);
  // A finger's tap on a side waits to see whether a second tap makes it a double tap.
  const pendingSide = useRef<number | null>(null);

  function cancelSide() {
    if (pendingSide.current !== null) window.clearTimeout(pendingSide.current);
    pendingSide.current = null;
  }

  useEffect(() => cancelSide, []);

  function apply(next: ZoomView) {
    current.current = next;
    setView(next);
  }

  function stageSize(): Size {
    const rect = stage.current?.getBoundingClientRect();
    return { width: rect?.width ?? 0, height: rect?.height ?? 0 };
  }

  function pointOf(event: { clientX: number; clientY: number }): Point {
    const rect = stage.current?.getBoundingClientRect();
    return { x: event.clientX - (rect?.left ?? 0), y: event.clientY - (rect?.top ?? 0) };
  }

  // Each change of fingers starts the gesture again from where the image is.
  function restart() {
    gesture.current = { view: current.current, points: [...pointers.current.values()] };
  }

  function down(event: PointerEvent<HTMLDivElement>) {
    // The first finger starts a new touch, so any finger still recorded was lifted unseen.
    if (event.isPrimary) pointers.current.clear();
    cancelSide();
    if (pointers.current.size === 0) {
      moved.current = false;
      swallowClick.current = false;
      swipeStart.current = pointOf(event);
    } else {
      // A second finger makes it a pinch.
      swipeStart.current = null;
    }
    pointers.current.set(event.pointerId, pointOf(event));
    restart();
  }

  function moveTo(event: PointerEvent<HTMLDivElement>) {
    if (!pointers.current.has(event.pointerId)) return;
    pointers.current.set(event.pointerId, pointOf(event));
    const start = gesture.current;
    const points = [...pointers.current.values()];
    if (points.length >= 2 && start.points.length >= 2) {
      moved.current = true;
      apply(
        pinch(
          start.view,
          middleOf(start.points[0], start.points[1]),
          distanceOf(start.points[0], start.points[1]),
          middleOf(points[0], points[1]),
          distanceOf(points[0], points[1]),
          stageSize(),
        ),
      );
    } else if (points.length === 1 && start.points.length === 1) {
      if (distanceOf(points[0], start.points[0]) > TAP_SLOP) moved.current = true;
      if (moved.current && start.view.scale > 1) apply(pan(start.view, start.points[0], points[0], stageSize()));
    }
  }

  function up(event: PointerEvent<HTMLDivElement>) {
    if (!pointers.current.delete(event.pointerId)) return;
    restart();
    if (moved.current) swallowClick.current = true;
    if (pointers.current.size > 0 || event.type !== "pointerup") return;
    const point = pointOf(event);
    const from = swipeStart.current;
    if (moved.current) {
      const dx = point.x - (from?.x ?? point.x);
      const dy = point.y - (from?.y ?? point.y);
      if (from && current.current.scale === 1 && Math.abs(dx) >= SWIPE_DISTANCE && Math.abs(dx) > 1.5 * Math.abs(dy)) {
        onSwipe(dx < 0 ? 1 : -1);
      }
      return;
    }
    const previous = lastTap.current;
    if (previous && event.timeStamp - previous.time < DOUBLE_TAP_MS && distanceOf(previous.point, point) < 30) {
      lastTap.current = null;
      swallowClick.current = true;
      const view = current.current;
      apply(view.scale > 1 ? UNZOOMED : zoomAt(view, point, TAP_SCALE, stageSize()));
    } else {
      lastTap.current = { time: event.timeStamp, point };
      const side = event.pointerType === "mouse" ? null : (event.target as Element).closest("button");
      if (side) {
        swallowClick.current = true;
        pendingSide.current = window.setTimeout(() => {
          pendingSide.current = null;
          swallowClick.current = false;
          side.click();
        }, DOUBLE_TAP_MS);
      }
    }
  }

  function wheel(event: WheelEvent<HTMLDivElement>) {
    const view = current.current;
    apply(zoomAt(view, pointOf(event), view.scale * (event.deltaY < 0 ? 1.2 : 1 / 1.2), stageSize()));
  }

  return (
    <div
      ref={stage}
      className={view.scale > 1 ? "remote-album-stage remote-album-zoomed" : "remote-album-stage"}
      onPointerDown={down}
      onPointerMove={moveTo}
      onPointerUp={up}
      onPointerCancel={up}
      onWheel={image ? wheel : undefined}
      onClickCapture={(event) => {
        if (!swallowClick.current) return;
        swallowClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      {image ? (
        <div
          className="remote-album-zoom"
          style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` }}
        >
          <img src={image} alt={alt} draggable={false} />
        </div>
      ) : (
        placeholder
      )}
      {children}
    </div>
  );
}
