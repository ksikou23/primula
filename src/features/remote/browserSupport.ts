// iPadOS Safari reports a Mac user agent, so touch support distinguishes it from a Mac.
export function isAppleMobile(): boolean {
  return (
    /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}

export function fullscreenSupported(): boolean {
  return (
    !isAppleMobile() &&
    document.fullscreenEnabled === true &&
    typeof HTMLElement.prototype.requestFullscreen === "function"
  );
}

export type WebKitPresentationVideo = HTMLVideoElement & {
  webkitSupportsPresentationMode?: (mode: string) => boolean;
  webkitSetPresentationMode?: (mode: string) => void;
  webkitPresentationMode?: string;
};

/** Safari on iOS offers picture-in-picture only through its own presentation mode. */
export function webkitPictureInPicture(video: HTMLVideoElement): boolean {
  const element = video as WebKitPresentationVideo;
  return (
    typeof element.webkitSetPresentationMode === "function" &&
    element.webkitSupportsPresentationMode?.("picture-in-picture") === true
  );
}

/** Home Screen web apps on iOS report picture-in-picture as available, but requests fail (WebKit bug 303885). */
export function appleMobileHomeScreenApp(): boolean {
  return (
    isAppleMobile() &&
    ((navigator as Navigator & { standalone?: boolean }).standalone === true ||
      window.matchMedia?.("(display-mode: standalone)").matches === true)
  );
}

export function pictureInPictureSupported(): boolean {
  return (
    (document.pictureInPictureEnabled === true &&
      typeof HTMLVideoElement.prototype.requestPictureInPicture === "function") ||
    webkitPictureInPicture(document.createElement("video"))
  );
}
