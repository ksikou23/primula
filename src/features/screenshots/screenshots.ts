import { invoke } from "@tauri-apps/api/core";

export type Screenshot = { path: string; modifiedAt: number };
export type ScreenshotList = { folder: string | null; screenshots: Screenshot[] };

const errorKeys: Record<string, string> = {
  window_not_found: "screenshots.errors.windowNotFound",
  window_minimized: "screenshots.errors.windowMinimized",
  capture_failed: "screenshots.errors.captureFailed",
  save_failed: "screenshots.errors.saveFailed",
  screenshot_busy: "screenshots.errors.busy",
  not_found: "screenshots.errors.notFound",
};

/** The message for an error from the backend. */
export function screenshotErrorKey(error: unknown, fallback = "screenshots.errors.failed"): string {
  return (typeof error === "string" && errorKeys[error]) || fallback;
}

export function takeScreenshot(gameId: string): Promise<string> {
  return invoke<string>("take_screenshot", { gameId });
}

function mimeType(path: string): string {
  const extension = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  if (extension === "jpg" || extension === "jpeg") return "image/jpeg";
  if (extension === "webp") return "image/webp";
  return "image/png";
}

export async function readScreenshot(gameId: string, path: string): Promise<Blob> {
  const bytes = await invoke<ArrayBuffer>("read_screenshot", { gameId, path });
  return new Blob([bytes], { type: mimeType(path) });
}

/** Thumbnails already made, by path and time, which stay until Primula closes as they are small. */
const thumbnails = new Map<string, string>();
/** Thumbnails on their way, as the list and the viewer's strip ask for the same ones. */
const pending = new Map<string, Promise<string>>();
const queue: (() => void)[] = [];
/** Thumbnails are made a few at a time, as each decodes a whole screenshot. */
const maxLoading = 3;
let loading = 0;

function thumbnailKey(screenshot: Screenshot): string {
  return `${screenshot.modifiedAt}:${screenshot.path}`;
}

export function cachedThumbnail(screenshot: Screenshot): string | undefined {
  return thumbnails.get(thumbnailKey(screenshot));
}

export function loadThumbnail(gameId: string, screenshot: Screenshot): Promise<string> {
  const cached = cachedThumbnail(screenshot);
  if (cached) return Promise.resolve(cached);
  const key = thumbnailKey(screenshot);
  const waiting = pending.get(key);
  if (waiting) return waiting;
  const next = new Promise<string>((resolve, reject) => {
    const run = () => {
      loading += 1;
      invoke<ArrayBuffer>("get_screenshot_thumbnail", { gameId, path: screenshot.path })
        .then((bytes) => {
          const url = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
          thumbnails.set(key, url);
          resolve(url);
        }, reject)
        .finally(() => {
          pending.delete(key);
          loading -= 1;
          queue.shift()?.();
        });
    };
    if (loading < maxLoading) run();
    else queue.push(run);
  });
  pending.set(key, next);
  return next;
}

export function forgetThumbnail(screenshot: Screenshot) {
  const key = thumbnailKey(screenshot);
  const url = thumbnails.get(key);
  if (url) URL.revokeObjectURL(url);
  thumbnails.delete(key);
}

/** Copies the image to the clipboard as PNG, the format the clipboard takes. */
export async function copyImage(blob: Blob): Promise<void> {
  let png = blob;
  if (blob.type !== "image/png") {
    const bitmap = await createImageBitmap(blob);
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
    bitmap.close();
    png = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((result) => (result ? resolve(result) : reject(new Error("No PNG"))), "image/png"),
    );
  }
  await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
}
