/**
 * Asks Primula's window of the remote to fill the screen, or not to. The page goes to an address that Primula watches
 * for and cancels: a page that the user has not just used cannot fill the screen itself, and a page from the remote's
 * origin gets no commands of Primula.
 */
export function requestWindowFullscreen(fullscreen: boolean) {
  window.location.assign(`/.primula/window-fullscreen?${fullscreen ? "on" : "off"}`);
}

/** Asks Primula to close its window of the remote, in the same way. */
export function requestWindowClose() {
  window.location.assign("/.primula/window-close");
}
