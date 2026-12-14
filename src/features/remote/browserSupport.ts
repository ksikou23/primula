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

type AudioSessionNavigator = Navigator & { audioSession?: { type: string } };

/** Safari 16.4 and later let a page choose how its audio goes with other apps' audio. */
export function audioSessionSupported(): boolean {
  return (navigator as AudioSessionNavigator).audioSession !== undefined;
}

/**
 * Plays the page's audio along with other apps' audio, which then neither stops nor is stopped by it, or leaves it to
 * the browser. Mixed audio follows the device's silent mode.
 */
export function mixAudioWithOtherApps(mix: boolean) {
  const session = (navigator as AudioSessionNavigator).audioSession;
  if (session) session.type = mix ? "ambient" : "auto";
}
