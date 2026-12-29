import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type PointerEvent,
} from "react";
import { useTranslation } from "react-i18next";
import { connectRemote, type RemoteConnection, type RemoteDialog, type RemoteInput } from "./remoteConnection";
import { RemoteInputController, type PointerInput } from "./remoteInput";
import {
  HostVolumePanel,
  volumeNotice as findVolumeNotice,
  VolumeNotices,
  parseVolumeState,
  type VolumeNotice,
} from "./HostVolumePanel";
import { RemoteGames, type AlbumGame, type RemoteGamesHandle } from "./RemoteGames";
import { RemoteAlbum, type AlbumTarget } from "./RemoteAlbum";
import { ScreenshotButton } from "./ScreenshotButton";
import { launchRequest, type LaunchRequest } from "./launchRequest";
import { requestWindowClose, requestWindowFullscreen } from "./primulaWindow";
import { LockScreen } from "./LockScreen";
import { RegisterPasskey } from "./RegisterPasskey";
import { formatInfoPlaytime, OutsideInfo, StreamInfo } from "./StreamInfo";
import { StreamStats } from "./StreamStats";
import { useDeviceSettings, type AutoDisplay, type StreamQuality } from "./deviceSettings";
import { RemoteSettingsPanel } from "./RemoteSettingsPanel";
import { AudioPromptDialog, MenuBarPanel, StreamHints, TextInputPanel } from "./StreamPanels";
import { blackBarPosition, videoPosition } from "./videoGeometry";
import {
  appleMobileHomeScreenApp,
  audioSessionSupported,
  fullscreenSupported,
  isAppleMobile,
  mixAudioWithOtherApps,
  pictureInPictureSupported,
  webkitPictureInPicture,
  type WebKitPresentationVideo,
} from "./browserSupport";
import { clearStoredThumbnails } from "./thumbnailStore";
import { useKeyboardFrame } from "./useKeyboardFrame";
import { useKeepTopOnRotate } from "./useKeepTopOnRotate";
import { GameExitDialog, useGameExit } from "./GameExit";
import { useStreamPlaytime } from "./useStreamPlaytime";
import { useWakeLock } from "./useWakeLock";
import { endNoticeKey, parseStreamGame, post, sessionStatus, streamAvailable, type StreamGame } from "./sessionApi";
import {
  Activity,
  AppWindow,
  ArrowLeft,
  Fullscreen,
  Gauge,
  Hand,
  Keyboard,
  Images,
  Lock,
  Maximize2,
  Menu,
  PictureInPicture2,
  Play,
  Plug,
  Power,
  Radio,
  RefreshCw,
  RotateCw,
  Settings,
  SlidersHorizontal,
  Square,
  Unplug,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";

function otherQuality(quality: StreamQuality): StreamQuality {
  return quality === "standard" ? "saver" : "standard";
}

type Registration = "checking" | "pair" | "locked" | "ready" | "error";
type DisplayMode = "normal" | "expanded" | "fullscreen";
const THREE_FINGER_HOLD_MS = 500;
/**
 * How long a connection may stay connecting. iOS may leave a home screen app's WebRTC unable to connect after a long
 * time in the background, where it neither connects nor fails until the app is closed.
 */
const CONNECTION_STALL_MS = 15_000;

/** Keeps a window that Primula opened showing only the stream when the page is loaded again. */
const STREAM_ONLY_KEY = "primula-remote-stream-only";

/** How long Primula's window of the remote shows why its stream ended before it closes. */
const STREAM_END_CLOSE_MS = 3000;
// How far one wheel event scrolls the page. One notch scrolls about 100px on Windows, which felt too little on an iPad.
const WHEEL_STEP_PX = 150;
// How quickly the page closes in on where the wheel sent it; about 95% of the way takes three times this.
const WHEEL_EASE_MS = 60;

function storedStreamOnly(): boolean {
  try {
    return window.sessionStorage.getItem(STREAM_ONLY_KEY) === "1";
  } catch {
    return false;
  }
}

function storeStreamOnly() {
  try {
    window.sessionStorage.setItem(STREAM_ONLY_KEY, "1");
  } catch (reason) {
    console.warn("Failed to keep the stream-only view:", reason);
  }
}

/**
 * Marks that the app has started, so that loading the page again is told apart from starting the app. Closing a home
 * screen app does not end the browser's session, which keeps the unlock cookie, but it does clear session storage.
 */
const STARTED_KEY = "primula-remote-started";

function storedStarted(): boolean {
  try {
    return window.sessionStorage.getItem(STARTED_KEY) === "1";
  } catch {
    return false;
  }
}

function storeStarted() {
  try {
    window.sessionStorage.setItem(STARTED_KEY, "1");
  } catch (reason) {
    console.warn("Failed to mark the remote as started:", reason);
  }
}

export function RemoteApp({ launch = null }: { launch?: LaunchRequest | null }) {
  const { t } = useTranslation();
  const [registration, setRegistration] = useState<Registration>("checking");
  // What Primula on the PC asked for when it opened the remote, until it is done.
  const pendingLaunch = useRef(launch);
  // Counts the requests that arrive while the remote is open, so that each one is carried out.
  const [launchRevision, setLaunchRevision] = useState(0);
  // A remote that Primula opened to play a game shows only that game's stream, as part of Primula.
  // It lasts as long as the window, also when the page is loaded again.
  const [streamOnly, setStreamOnly] = useState(() => Boolean(launch?.gameId) || storedStreamOnly());
  // Whether Primula's window fills the screen for the expanded view, in place of fullscreen.
  const windowFullscreen = useRef(false);
  // A stream-only page loaded again opens the stream it showed, which it has no other way to reach.
  const reopenStream = useRef(!launch?.gameId && storedStreamOnly());
  // Whether the device asks for a passkey, and whether the PC accepts registering one now.
  const [lockable, setLockable] = useState(false);
  const [backgroundLockMs, setBackgroundLockMs] = useState(0);
  const [passkeyRegistration, setPasskeyRegistration] = useState(false);
  const [autoUnlock, setAutoUnlock] = useState(false);
  const [name, setName] = useState("");
  const [pin, setPin] = useState("");
  const [busy, setBusy] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const [connected, setConnected] = useState(false);
  const [inputReady, setInputReady] = useState(false);
  const [controlChannel, setControlChannel] = useState(false);
  const [available, setAvailable] = useState(false);
  const [connectAfterStart, setConnectAfterStart] = useState(false);
  const [rechecking, setRechecking] = useState(false);
  const [screen, setScreen] = useState<"library" | "stream">("library");
  const [error, setError] = useState("");
  const [inputError, setInputError] = useState("");
  const [connectionError, setConnectionError] = useState("");
  const [playbackError, setPlaybackError] = useState<"" | "playError" | "audioBlocked">("");
  const [audioPrompt, setAudioPrompt] = useState(false);
  const [muted, setMuted] = useState(false);
  const [sessionError, setSessionError] = useState("");
  const [endNotice, setEndNotice] = useState("");
  const [displayMode, setDisplayMode] = useState<DisplayMode>("normal");
  const [displayError, setDisplayError] = useState("");
  const [showStreamStats, setShowStreamStats] = useState(false);
  // The registered game being streamed, whose saved point black-bar input uses.
  const [streamGame, setStreamGame] = useState<StreamGame | null>(null);
  const remoteGames = useRef<RemoteGamesHandle>(null);
  // While set, the next press on the game screen chooses the black-bar point instead of reaching the game.
  const [pickingBlackBarPoint, setPickingBlackBarPoint] = useState(false);
  const [canFullscreen] = useState(fullscreenSupported);
  const [homeScreenApp] = useState(appleMobileHomeScreenApp);
  // Home Screen web apps keep the button to explain that Safari offers picture-in-picture instead.
  const [canPictureInPicture] = useState(() => homeScreenApp || pictureInPictureSupported());
  const [pictureInPicture, setPictureInPicture] = useState(false);
  const unavailableFeatures = [
    ...(canFullscreen ? [] : ["fullscreen"]),
    ...(canPictureInPicture && !homeScreenApp ? [] : ["pictureInPicture"]),
  ];
  const [appleMobile] = useState(isAppleMobile);
  // Safari on iOS plays a stream's audio only after the user's action on the page.
  const canAutoEnableAudio = !appleMobile;
  const [settings, updateSettings] = useDeviceSettings(canFullscreen);
  // Read when a connection starts, which keeps its callbacks.
  const autoEnableAudio = useRef(false);
  autoEnableAudio.current = canAutoEnableAudio && settings.autoEnableAudio;
  const [canMixAudio] = useState(audioSessionSupported);
  const mixAudio = canMixAudio && settings.mixAudio;
  useEffect(() => {
    if (canMixAudio) mixAudioWithOtherApps(mixAudio);
  }, [canMixAudio, mixAudio]);
  const { streamVolume } = settings;
  const {
    blackBarClick,
    blackBarTarget,
    blackBarPoints,
    mouseHover,
    reverseWheel,
    reverseSwipe,
    fixedWheelScroll,
    hideUnavailableButtons,
    autoDisplay,
    threeFingerDisplay,
    middleHoldDisplay,
  } = settings;
  const savedGamePoint = streamGame ? blackBarPoints[streamGame.gameId] : undefined;
  const savedPoint = useMemo(
    () => (savedGamePoint ? { x: savedGamePoint.x, y: savedGamePoint.y } : null),
    [savedGamePoint],
  );
  const [settingsOpen, setSettingsOpen] = useState(false);
  // The album, with the games it lists when opened from the library or the streamed game it shows alone.
  const [album, setAlbum] = useState<{ games: AlbumGame[]; target: AlbumTarget | null } | null>(null);
  // Settings and the album each take the place of the library and the stream.
  const panelOpen = settingsOpen || album !== null;
  const [textInputOpen, setTextInputOpen] = useState(false);
  const [hostVolumeOpen, setHostVolumeOpen] = useState(false);
  const [menuBarOpen, setMenuBarOpen] = useState(false);
  const [captureNotice, setCaptureNotice] = useState<VolumeNotice | null>(null);
  // Kept across reconnections so the notice does not return every time the stream restarts.
  const [wheelNoticeClosed, setWheelNoticeClosed] = useState(false);
  const [textInput, setTextInput] = useState("");
  const keyboardFrame = useKeyboardFrame(textInputOpen);
  // Where the clock and playtime go on the video. Typing shows only the video and the text panel, like the expanded view.
  const inPage = displayMode === "normal" && !keyboardFrame;
  const normalVideoInfo = settings.normalInfo === "overlay" ? "overlay" : "none";
  const videoInfo = inPage ? normalVideoInfo : settings.expandedInfo;
  const outsideInfo = inPage && settings.normalInfo === "outside";
  const streamPlaytime = useStreamPlaytime(
    connected && settings.infoPlaytime !== "none" && (outsideInfo || videoInfo !== "none"),
  );
  const playtimeText =
    streamPlaytime &&
    formatInfoPlaytime(settings.infoPlaytime === "total" ? streamPlaytime.totalSeconds : streamPlaytime.sessionSeconds);
  const hasInfo = settings.showClock || playtimeText !== null;
  useKeepTopOnRotate();
  const [stopBusy, setStopBusy] = useState(false);
  const [dialog, setDialog] = useState<RemoteDialog | null>(null);
  // Menus open only from the game itself, not over a dialog or another menu.
  const menuBar = dialog?.status === "game" && dialog.menuBar?.length ? dialog.menuBar : null;
  const display = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const dialogImage = useRef<HTMLImageElement>(null);
  const dialogView = useRef<number | null>(0);
  const dialogState = useRef<RemoteDialog | null>(null);
  const stopPending = useRef(false);
  const connection = useRef<RemoteConnection | null>(null);
  const stream = useRef<MediaStream | null>(null);
  const generation = useRef(0);
  const playbackAttempt = useRef(0);
  const audioPromptOffered = useRef(false);
  const mutedByUser = useRef(false);
  const displayRequest = useRef(0);
  const pendingAutoDisplay = useRef(false);
  const streamRevision = useRef(0);
  const streamIdentity = useRef<string | null>(null);
  const resumeStream = useRef(false);
  // When the app went to the background, to lock it after the time set on the PC.
  const hiddenAt = useRef<number | null>(null);
  const resumeWatchUntil = useRef(0);
  const resumeAudio = useRef<"enabled" | "muted" | null>(null);
  const stallTimer = useRef<number | undefined>(undefined);
  const lastAudio = useRef<"enabled" | "muted" | null>(null);
  const availableRef = useRef(available);
  availableRef.current = available;
  const streamPending = useRef(false);
  const sendInput = useRef<(input: RemoteInput) => boolean>(() => false);
  const controls = useRef<RemoteInputController | null>(null);
  const touches = useRef(new Set<number>());
  const suppressTouches = useRef(false);
  const pageTouches = useRef(new Set<number>());
  const threeFingerAction = useRef<(run: boolean) => boolean>(() => false);
  const openDisplayByMiddleHold = useRef<() => void>(() => {});
  const displayModeRef = useRef(displayMode);
  displayModeRef.current = displayMode;
  const latestSettings = useRef(settings);
  latestSettings.current = settings;
  const pageMiddlePress = useRef<{ id: number; x: number; y: number; timer: number } | null>(null);
  const threeFingerGesture = useRef<{ fingers: number; ended: boolean; timer: number } | null>(null);
  const middlePress = useRef<{ id: number; x: number; y: number; timer: number } | null>(null);
  if (!controls.current) controls.current = new RemoteInputController((input) => sendInput.current(input));

  const gameExit = useGameExit({ request: remoteActionRequest, generation, setError, endNotice });
  const cancelGameExit = gameExit.cancel;

  const clearMiddlePress = useCallback(() => {
    if (middlePress.current) window.clearTimeout(middlePress.current.timer);
    middlePress.current = null;
  }, []);

  const exitDisplay = useCallback(async () => {
    displayRequest.current++;
    controls.current?.cancel();
    clearMiddlePress();
    if (display.current && document.fullscreenElement === display.current) {
      try {
        await document.exitFullscreen();
      } catch (reason) {
        console.error("Failed to exit fullscreen:", reason);
        setDisplayError(t("remote.fullscreenExitError"));
        return;
      }
    }
    setDisplayMode("normal");
    setDisplayError("");
  }, [clearMiddlePress, t]);

  const clearMedia = useCallback(() => {
    if (stream.current && video.current) {
      lastAudio.current = !video.current.muted ? "enabled" : mutedByUser.current ? "muted" : null;
    }
    playbackAttempt.current++;
    audioPromptOffered.current = false;
    mutedByUser.current = false;
    setAudioPrompt(false);
    setMuted(false);
    controls.current?.cancel(false);
    clearMiddlePress();
    touches.current.clear();
    suppressTouches.current = false;
    dialogView.current = 0;
    dialogState.current = null;
    setDialog(null);
    stream.current?.getTracks().forEach((track) => track.stop());
    stream.current = null;
    if (video.current) video.current.srcObject = null;
  }, [clearMiddlePress]);

  const disconnect = useCallback(() => {
    window.clearTimeout(stallTimer.current);
    resumeWatchUntil.current = 0;
    resumeAudio.current = null;
    cancelGameExit();
    controls.current?.cancel();
    generation.current++;
    connection.current?.close();
    connection.current = null;
    streamIdentity.current = null;
    clearMedia();
    setConnecting(false);
    setConnected(false);
    setInputReady(false);
    setControlChannel(false);
    setPlaybackError("");
    setConnectionError("");
    setInputError("");
    void exitDisplay();
  }, [cancelGameExit, clearMedia, exitDisplay]);

  const streamChanged = useCallback(
    (active: boolean) => {
      streamRevision.current++;
      if (active) setEndNotice("");
      if (!active) {
        disconnect();
        setConnectAfterStart(false);
        setScreen("library");
      }
      setAvailable(active);
    },
    [disconnect],
  );

  const streamReady = useCallback(() => {
    streamChanged(true);
    pendingAutoDisplay.current = true;
    setScreen("stream");
    setConnectAfterStart(true);
  }, [streamChanged]);

  // Leaves the stream first, like going back to the list, so its end is not reported as a switch by another
  // device. The list then starts the game's stream again and shows the progress.
  function restartWithOtherQuality() {
    if (!streamGame?.quality) return;
    const { gameId, quality } = streamGame;
    disconnect();
    setScreen("library");
    remoteGames.current?.restartStream(gameId, otherQuality(quality));
  }

  const unauthorized = useCallback(() => {
    streamRevision.current++;
    disconnect();
    setConnectAfterStart(false);
    setAvailable(false);
    setEndNotice("");
    setRegistration("pair");
    setScreen("library");
    setSettingsOpen(false);
  }, [disconnect]);

  // A device that is no longer paired keeps none of the PC's covers.
  useEffect(() => {
    if (registration === "pair") void clearStoredThumbnails();
  }, [registration]);

  /** Shows the lock screen. `autoUnlock` asks for the passkey at once, for when the owner has just opened the app. */
  const showLock = useCallback(
    (autoUnlock = false) => {
      setAutoUnlock(autoUnlock);
      streamRevision.current++;
      disconnect();
      setConnectAfterStart(false);
      setEndNotice("");
      setRegistration("locked");
      setScreen("library");
      setSettingsOpen(false);
    },
    [disconnect],
  );

  /** Locks the device now, also on the PC, so that its stream and input end there too. */
  const lockNow = useCallback(
    (autoUnlock = false) => {
      showLock(autoUnlock);
      void post("/api/unlock/lock", {}).catch((reason) => console.error("Failed to lock the remote:", reason));
    },
    [showLock],
  );

  const streamSwitched = useCallback(() => {
    streamRevision.current++;
    streamIdentity.current = null;
    disconnect();
    setConnectAfterStart(false);
    setScreen("library");
    setEndNotice(t("remote.streamSwitched"));
  }, [disconnect, t]);

  sendInput.current = (input) => {
    if (dialogView.current === null) return false;
    try {
      if (!connection.current) throw new Error("Input channel is not available");
      connection.current.sendInput(input, dialogView.current);
      return true;
    } catch (reason) {
      connection.current?.close();
      setInputError(`${t("remote.inputError")}: ${reason instanceof Error ? reason.message : String(reason)}`);
      return false;
    }
  };

  useEffect(() => {
    const cancel = () => controls.current?.cancel();
    const visibility = () => {
      if (document.hidden) cancel();
    };
    window.addEventListener("blur", cancel);
    window.addEventListener("pagehide", disconnect);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      window.removeEventListener("blur", cancel);
      window.removeEventListener("pagehide", disconnect);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [disconnect]);

  useWakeLock(connected);

  // The device with control sets the stream's volume, again whenever it gains control.
  useEffect(() => {
    if (!inputReady) return;
    try {
      connection.current?.setStreamVolume(streamVolume);
    } catch (reason) {
      console.error("Failed to set the stream volume:", reason);
    }
  }, [inputReady, streamVolume]);

  useEffect(() => {
    const fullscreenChanged = () => {
      if (document.fullscreenElement === display.current && display.current) {
        setDisplayMode("fullscreen");
      } else {
        displayRequest.current++;
        setDisplayMode((current) => (current === "fullscreen" ? "normal" : current));
        controls.current?.cancel();
      }
    };
    const keyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && displayMode !== "normal") {
        event.preventDefault();
        void exitDisplay();
      }
    };
    document.addEventListener("fullscreenchange", fullscreenChanged);
    window.addEventListener("keydown", keyDown);
    return () => {
      document.removeEventListener("fullscreenchange", fullscreenChanged);
      window.removeEventListener("keydown", keyDown);
    };
  }, [displayMode, exitDisplay]);

  useLayoutEffect(() => {
    const element = display.current;
    const viewport = window.visualViewport;
    if (displayMode !== "expanded" || !element || !viewport) return;
    const update = () => {
      element.style.left = `${viewport.offsetLeft}px`;
      element.style.top = `${viewport.offsetTop}px`;
      element.style.width = `${viewport.width}px`;
      element.style.height = `${viewport.height}px`;
    };
    update();
    viewport.addEventListener("resize", update);
    viewport.addEventListener("scroll", update);
    window.addEventListener("resize", update);
    return () => {
      viewport.removeEventListener("resize", update);
      viewport.removeEventListener("scroll", update);
      window.removeEventListener("resize", update);
      element.style.removeProperty("left");
      element.style.removeProperty("top");
      element.style.removeProperty("width");
      element.style.removeProperty("height");
    };
  }, [displayMode, available, registration]);

  useLayoutEffect(() => {
    if (dialog?.status === "game" && dialogState.current?.view === dialog.view) {
      dialogView.current = dialog.view;
    }
  }, [dialog]);

  useEffect(() => {
    if (!inputReady || screen !== "stream") setTextInputOpen(false);
  }, [inputReady, screen]);

  useEffect(() => {
    if (!inputReady || screen !== "stream" || !menuBar) setMenuBarOpen(false);
  }, [inputReady, screen, menuBar]);

  useEffect(() => {
    if (!connected || screen !== "stream") setHostVolumeOpen(false);
  }, [connected, screen]);

  const captureNoticeView = (notice: VolumeNotice) => (
    <VolumeNotices
      notice={notice}
      request={remoteActionRequest}
      onChange={setCaptureNotice}
      onClose={() => setCaptureNotice(null)}
    />
  );

  const wheelNoticeView = connected && streamGame?.wheelMissing && !wheelNoticeClosed && (
    <div className="remote-capture-notice remote-dismissible-notice" role="status">
      <p className="remote-volume-note">{t("remote.wheelMissing")}</p>
      <button type="button" onClick={() => setWheelNoticeClosed(true)}>
        {t("remote.dismissWheelMissing")}
      </button>
    </div>
  );

  // A capture volume lowered in the PC's mixer is remembered by Windows and silences every later stream.
  // Audio isolation that failed leaves the game audible on the PC, which the remote side cannot notice by ear.
  useEffect(() => {
    setCaptureNotice(null);
    if (!connected) return;
    let cancelled = false;
    remoteActionRequest("/api/game/volume", {})
      .then((value) => {
        if (!cancelled) setCaptureNotice(findVolumeNotice(parseVolumeState(value)));
      })
      .catch((reason: unknown) => {
        if (!cancelled) console.error("Failed to check the stream capture volume:", reason);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- asked once per connection
  }, [connected]);

  useEffect(() => {
    setStreamGame(null);
    if (!connected) return;
    let cancelled = false;
    remoteActionRequest("/api/game/current", {})
      .then((value) => {
        if (cancelled) return;
        const game = parseStreamGame(value);
        setStreamGame(game);
        // Keep a saved point's title current when the game has been renamed since.
        if (game)
          updateSettings(({ blackBarPoints: points }) => {
            const point = points[game.gameId];
            return point && point.title !== game.title
              ? { blackBarPoints: { ...points, [game.gameId]: { ...point, title: game.title } } }
              : {};
          });
      })
      .catch((reason: unknown) => {
        if (!cancelled) console.error("Failed to check the streamed game:", reason);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- asked once per connection
  }, [connected]);

  useEffect(() => {
    const element = video.current;
    if (!element || !inputReady) return;
    const wheel = (event: WheelEvent) => {
      if (pickingBlackBarPoint) return;
      const image = dialogState.current?.status === "image" ? dialogImage.current : null;
      const position =
        videoPosition(element, event.clientX, event.clientY, image) ??
        (blackBarClick
          ? blackBarPosition(element, event.clientX, event.clientY, blackBarTarget, savedPoint, image)
          : null);
      if (!position || !event.deltaY) return;
      event.preventDefault();
      controls.current?.wheel(position, event.deltaY, reverseWheel);
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  }, [registration, inputReady, blackBarClick, blackBarTarget, savedPoint, pickingBlackBarPoint, reverseWheel]);

  useEffect(() => {
    if (!fixedWheelScroll || displayMode !== "normal") return;
    let frame: number | undefined;
    let last = 0;
    // Kept here because Safari rounds the page's own position, which would stall small movements.
    let position = 0;
    let target = 0;
    const stop = () => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
    };
    const step = (now: number) => {
      position += (target - position) * (1 - Math.exp(-Math.max(0, now - last) / WHEEL_EASE_MS));
      last = now;
      const done = Math.abs(target - position) < 0.5;
      window.scrollTo(0, done ? target : position);
      frame = done ? undefined : requestAnimationFrame(step);
    };
    const wheel = (event: WheelEvent) => {
      // The video already sent this one to the game.
      if (event.defaultPrevented) return;
      // Zooming, sideways scrolling, and dialogs and messages that scroll by themselves stay with the browser.
      if (event.ctrlKey || Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
      if (
        event.target instanceof Element &&
        event.target.closest("dialog, .remote-sandboxie-reminder-message, .remote-display-error")
      )
        return;
      event.preventDefault();
      const direction = Math.sign(event.deltaY);
      const moving = frame !== undefined;
      if (!moving) position = window.scrollY;
      // Turning the wheel the other way takes effect at once instead of first undoing what is left.
      const from = moving && Math.sign(target - position) === direction ? target : position;
      const end = document.documentElement.scrollHeight - window.innerHeight;
      target = Math.max(0, Math.min(end, from + direction * WHEEL_STEP_PX));
      if (!moving) {
        last = performance.now();
        frame = requestAnimationFrame(step);
      }
    };
    window.addEventListener("wheel", wheel, { passive: false });
    // A touch or a press on the scroll bar takes over from the wheel.
    window.addEventListener("pointerdown", stop);
    return () => {
      stop();
      window.removeEventListener("wheel", wheel);
      window.removeEventListener("pointerdown", stop);
    };
  }, [fixedWheelScroll, displayMode]);

  const checkSession = useCallback(
    async (signal?: AbortSignal, background = false, autoUnlock = false) => {
      if (!background) setRegistration("checking");
      setError("");
      setConnectionError("");
      setSessionError("");
      try {
        // Opening the remote does not wait for another PC, which may be off, to tell about its stream.
        const response = await post("/api/session", background ? {} : { skipPeer: true }, signal);
        if (signal?.aborted) return null;
        if (response.ok) {
          const status = await sessionStatus(response);
          if (signal?.aborted) return null;
          setLockable(status.lockable);
          setBackgroundLockMs(status.backgroundLockMs);
          setPasskeyRegistration(status.passkeyRegistration);
          // Starting the app asks for the passkey again even while the PC still keeps the device unlocked; loading the
          // page again does not.
          if (!storedStarted() && status.lockable && !status.locked) {
            await post("/api/unlock/lock", {}, signal).catch((reason: unknown) => {
              if (!signal?.aborted) console.error("Failed to lock the remote at start:", reason);
            });
            if (signal?.aborted) return null;
            storeStarted();
            showLock(true);
            return null;
          }
          storeStarted();
          if (status.locked) {
            showLock(autoUnlock);
            return null;
          }
          streamPending.current = status.streamPending;
          setAvailable(status.available);
          setRegistration("ready");
          return status;
        } else if (response.status === 401) setRegistration("pair");
        else throw new Error(`HTTP ${response.status}`);
      } catch (reason) {
        if (signal?.aborted) return null;
        console.error("Failed to check remote session:", reason);
        setRegistration("error");
        setError(t("remote.sessionError"));
      }
      return null;
    },
    [showLock, t],
  );

  const unlocked = useCallback(() => void checkSession(), [checkSession]);

  const recheckStream = useCallback(async () => {
    const identity = streamIdentity.current;
    const wasAvailable = availableRef.current;
    disconnect();
    resumeAudio.current = lastAudio.current;
    const current = generation.current;
    const revision = streamRevision.current;
    setRechecking(true);
    try {
      // Keep the stream screen mounted while checking, and skip reconnecting if the user left or reconnected meanwhile.
      const status = await checkSession(undefined, true);
      if (!status || current !== generation.current || revision !== streamRevision.current) return;
      if (identity && status.switchedStreamIds.includes(identity)) {
        streamSwitched();
        setAvailable(status.available);
      } else if (!status.available) {
        if (!wasAvailable) return;
        const notice = endNoticeKey(status.endReason);
        if (notice) {
          setEndNotice(t(notice));
          setScreen("library");
        } else {
          setConnectionError(t("remote.streamFailed"));
        }
      } else {
        setConnectAfterStart(true);
        return;
      }
      resumeAudio.current = null;
    } finally {
      setRechecking(false);
    }
  }, [checkSession, disconnect, streamSwitched, t]);

  useEffect(() => {
    const leave = () => {
      if (!resumeStream.current) resumeStream.current = screen === "stream" && available && (connected || connecting);
    };
    const resume = () => {
      if (document.hidden || !resumeStream.current) return;
      resumeStream.current = false;
      if (screen !== "stream") return;
      // iOS may report the connection as alive until shortly after returning, so keep watching for a drop.
      if (connected) resumeWatchUntil.current = Date.now() + 10000;
      else void recheckStream();
    };
    const hide = () => {
      hiddenAt.current ??= Date.now();
      leave();
    };
    const show = () => {
      const away = hiddenAt.current === null ? 0 : Date.now() - hiddenAt.current;
      hiddenAt.current = null;
      if (lockable && registration === "ready" && away >= backgroundLockMs) {
        resumeStream.current = false;
        lockNow(true);
        return;
      }
      resume();
    };
    const visibility = () => {
      if (document.hidden) hide();
      else show();
    };
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("pagehide", hide);
    window.addEventListener("pageshow", show);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("pagehide", hide);
      window.removeEventListener("pageshow", show);
    };
  }, [available, backgroundLockMs, connected, connecting, lockNow, lockable, recheckStream, registration, screen]);

  useEffect(() => {
    if (connected || Date.now() > resumeWatchUntil.current) return;
    resumeWatchUntil.current = 0;
    void recheckStream();
  }, [connected, recheckStream]);

  useEffect(() => {
    const controller = new AbortController();
    // Only the launch asks for the passkey at once; asking again after an unlock could repeat without end.
    void checkSession(controller.signal, false, true);
    return () => {
      controller.abort();
      // eslint-disable-next-line react-hooks/exhaustive-deps -- a counter, not a node; the latest value is meant
      generation.current++;
      connection.current?.close();
      connection.current = null;
      clearMedia();
    };
  }, [checkSession, clearMedia]);

  useEffect(() => {
    if (registration !== "ready" && registration !== "locked") return;
    const controller = new AbortController();
    let timer: number;
    const refresh = async () => {
      const revision = streamRevision.current;
      const request = new AbortController();
      const abort = () => request.abort();
      controller.signal.addEventListener("abort", abort, { once: true });
      const timeout = window.setTimeout(abort, 10000);
      try {
        const response = await post("/api/session", {}, request.signal);
        if (controller.signal.aborted) return;
        if (response.status === 401) {
          unauthorized();
          setSessionError("");
          return;
        }
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const status = await sessionStatus(response);
        if (controller.signal.aborted) return;
        setLockable(status.lockable);
        setBackgroundLockMs(status.backgroundLockMs);
        setPasskeyRegistration(status.passkeyRegistration);
        const { available: canStream, endReason } = status;
        if (status.locked) {
          if (registration === "ready") showLock();
        } else if (registration === "locked") {
          // The PC no longer asks this device for a passkey. While it does, only the lock screen unlocks it.
          if (!status.lockable) void checkSession(undefined, true);
        } else if (revision === streamRevision.current) {
          const notice = endNoticeKey(endReason);
          if (!canStream && availableRef.current && notice) {
            setEndNotice(t(notice));
            setConnectionError("");
            setScreen("library");
          }
          if (!canStream && connection.current) disconnect();
          if (!canStream && availableRef.current && !notice) setConnectionError(t("remote.streamFailed"));
          setAvailable(canStream);
        }
        setSessionError("");
      } catch (reason) {
        if (controller.signal.aborted) return;
        console.error("Failed to refresh remote session:", reason);
        setSessionError(t("remote.sessionError"));
      } finally {
        window.clearTimeout(timeout);
        controller.signal.removeEventListener("abort", abort);
      }
      if (!controller.signal.aborted) timer = window.setTimeout(() => void refresh(), 3000);
    };
    timer = window.setTimeout(() => void refresh(), streamPending.current ? 0 : 3000);
    streamPending.current = false;
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [registration, checkSession, disconnect, showLock, unauthorized, t]);

  // Primula opens another game in a window that is already open by changing only the fragment, which does not
  // load the page again.
  useEffect(() => {
    function hashChanged() {
      const url = new URL(window.location.href);
      const request = launchRequest(url);
      if (!request) return;
      window.history.replaceState(null, "", url.pathname);
      pendingLaunch.current = request;
      if (request.gameId) {
        reopenStream.current = false;
        setStreamOnly(true);
      }
      setLaunchRevision((revision) => revision + 1);
    }
    window.addEventListener("hashchange", hashChanged);
    return () => window.removeEventListener("hashchange", hashChanged);
  }, []);

  // A remote that Primula opens pairs with the ticket it passes, without a PIN for the user to enter.
  useEffect(() => {
    const request = pendingLaunch.current;
    if (registration !== "pair" || !request?.ticket) return;
    const ticket = request.ticket;
    pendingLaunch.current = { ...request, ticket: null };
    void (async () => {
      setBusy(true);
      setError("");
      try {
        const response = await post("/api/pair", { ticket, name: request.name || t("remote.thisPc") });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        setAvailable(await streamAvailable(response));
        setRegistration("ready");
      } catch (reason) {
        console.error("Failed to pair with the ticket from Primula:", reason);
        setError(t("remote.ticketPairError"));
      } finally {
        setBusy(false);
      }
    })();
  }, [registration, launchRevision, t]);

  useEffect(() => {
    const gameId = pendingLaunch.current?.gameId;
    if (registration !== "ready" || !gameId) return;
    pendingLaunch.current = null;
    // The game replaces the one shown, as when it is chosen from the list.
    if (connection.current) disconnect();
    setScreen("library");
    setSettingsOpen(false);
    remoteGames.current?.playGame(gameId);
  }, [registration, launchRevision, disconnect]);

  async function pair(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const response = await post("/api/pair", { pin, name });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      setAvailable(await streamAvailable(response));
      setPin("");
      setRegistration("ready");
    } catch (reason) {
      console.error("Failed to pair remote device:", reason);
      setError(t("remote.pairError"));
    } finally {
      setBusy(false);
    }
  }

  async function remoteActionRequest(path: string, body: object): Promise<unknown> {
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), 12000);
    try {
      const response = await post(path, body, controller.signal);
      // Either way the app leaves for another screen, so callers treat both alike.
      if (response.status === 401 || response.status === 423) {
        if (response.status === 401) unauthorized();
        else showLock();
        throw new Error("unauthorized");
      }
      if (response.status === 504) throw new Error("unknown_outcome");
      if (!response.ok) {
        if (response.status === 409) {
          const value: unknown = await response.json();
          if (value && typeof value === "object" && "error" in value && typeof value.error === "string") {
            throw new Error(value.error);
          }
        }
        throw new Error(`HTTP ${response.status}`);
      }
      return await response.json();
    } catch (reason) {
      if (controller.signal.aborted || reason instanceof TypeError) throw new Error("unknown_outcome");
      throw reason;
    } finally {
      window.clearTimeout(timer);
    }
  }

  function takeControl() {
    try {
      if (!connection.current) throw new Error("Input channel is not available");
      setError("");
      connection.current.takeControl();
    } catch (reason) {
      console.error("Failed to request remote control:", reason);
      setError(t("remote.inputError"));
    }
  }

  function restoreWindow() {
    try {
      if (!connection.current) throw new Error("Input channel is not available");
      setInputError("");
      connection.current.restoreWindow();
    } catch (reason) {
      console.error("Failed to request window restore:", reason);
      setInputError(t("remote.restoreWindowError"));
    }
  }

  async function stopStream() {
    if (stopPending.current) return;
    stopPending.current = true;
    setStopBusy(true);
    setError("");
    const revision = streamRevision.current;
    try {
      await remoteActionRequest("/api/stream/stop", {});
      if (revision === streamRevision.current) {
        streamChanged(false);
        // Primula's window tells why it closes in a moment.
        if (streamOnly) setEndNotice(t("remote.streamStopped"));
      }
    } catch (reason) {
      if (revision !== streamRevision.current) return;
      console.error("Failed to stop remote stream:", reason);
      const code = reason instanceof Error ? reason.message : "";
      if (code !== "unauthorized")
        setError(t(code === "unknown_outcome" ? "remote.gameErrors.unknown_outcome" : "remote.stopStreamError"));
    } finally {
      stopPending.current = false;
      setStopBusy(false);
    }
  }

  // An automatic attempt at the audio that the browser blocks offers the audio as when it is not tried.
  const play = useCallback((enableAudio: boolean, automatic = false) => {
    const element = video.current;
    const activeStream = stream.current;
    if (!element || !activeStream) return;
    const attempt = ++playbackAttempt.current;
    if (enableAudio) {
      mutedByUser.current = false;
      element.muted = false;
      setMuted(false);
    }
    const current = () => stream.current === activeStream && playbackAttempt.current === attempt;
    const played = (audioBlocked = false) => {
      if (!current()) return;
      const offerAudio =
        element.muted &&
        !mutedByUser.current &&
        (!enableAudio || automatic) &&
        activeStream.getAudioTracks().length > 0 &&
        !audioPromptOffered.current;
      // The prompt already explains how to enable the audio that the browser blocked.
      setPlaybackError(audioBlocked && !offerAudio ? "audioBlocked" : "");
      if (offerAudio) {
        audioPromptOffered.current = true;
        setAudioPrompt(true);
      }
    };
    void element
      .play()
      .then(() => {
        played();
      })
      .catch((reason: unknown) => {
        if (!current()) return;
        console.error("Remote video playback failed:", reason);
        if (!element.muted && reason instanceof DOMException && reason.name === "NotAllowedError") {
          element.muted = true;
          setMuted(true);
          void element
            .play()
            .then(() => played(true))
            .catch((mutedReason: unknown) => {
              if (!current()) return;
              console.error("Muted remote video playback failed:", mutedReason);
              setPlaybackError("playError");
            });
        } else {
          setPlaybackError("playError");
        }
      });
  }, []);

  useEffect(() => {
    const element = video.current;
    if (!element) return;
    const entered = () => setPictureInPicture(true);
    // A pause from the picture-in-picture window leaves no control to resume the live stream, so resume on return.
    // Closing the window keeps the page in the background, where playing would only continue the audio, so pause until
    // the page is shown again. Safari on iOS can report the page as visible while it stays behind the Home Screen, so the
    // page there also counts as in the background while it lacks focus, and a playback the system resumes meanwhile is
    // paused again. Desktop browsers give the focus to the picture-in-picture window, so only the visibility counts there. Focus can return without an event, and later than the page is shown, so the page being shown, focused or
    // touched resumes it, and the focus is checked again while waiting. Safari plays a stream resumed from the background
    // only muted without a user action, so it resumes muted and offers the audio again as when the stream started; a
    // stream resumed in front keeps its audio, and is offered it again if the browser blocks it.
    let resumeWhenShown = false;
    let recheck: number | undefined;
    const focusMatters = isAppleMobile();
    const inBackground = () => document.hidden || (focusMatters && !document.hasFocus());
    const stopWaiting = () => {
      resumeWhenShown = false;
      window.clearInterval(recheck);
      recheck = undefined;
    };
    const resumePlayback = () => {
      const fromBackground = resumeWhenShown;
      stopWaiting();
      if (!element.paused || !stream.current) return;
      if (!element.muted) {
        audioPromptOffered.current = false;
        if (fromBackground) {
          element.muted = true;
          setMuted(true);
        }
      }
      play(false);
    };
    const resume = () => {
      if (!inBackground()) {
        resumePlayback();
        return;
      }
      element.pause();
      resumeWhenShown = true;
      recheck ??= window.setInterval(() => {
        if (!inBackground()) resumePlayback();
      }, 1000);
    };
    const shown = () => {
      if (resumeWhenShown && !document.hidden) resumePlayback();
    };
    const played = () => {
      if (resumeWhenShown && inBackground()) element.pause();
    };
    const left = () => {
      setPictureInPicture(false);
      resume();
    };
    const presentationChanged = () => {
      const active = (element as WebKitPresentationVideo).webkitPresentationMode === "picture-in-picture";
      setPictureInPicture(active);
      if (!active) resume();
    };
    element.addEventListener("enterpictureinpicture", entered);
    element.addEventListener("leavepictureinpicture", left);
    element.addEventListener("webkitpresentationmodechanged", presentationChanged);
    element.addEventListener("play", played);
    document.addEventListener("visibilitychange", shown);
    window.addEventListener("focus", shown);
    window.addEventListener("pointerdown", shown);
    return () => {
      stopWaiting();
      element.removeEventListener("enterpictureinpicture", entered);
      element.removeEventListener("leavepictureinpicture", left);
      element.removeEventListener("webkitpresentationmodechanged", presentationChanged);
      element.removeEventListener("play", played);
      document.removeEventListener("visibilitychange", shown);
      window.removeEventListener("focus", shown);
      window.removeEventListener("pointerdown", shown);
    };
  }, [screen, available, play]);

  function toggleMute() {
    const element = video.current;
    if (!element || !stream.current) return;
    if (element.muted) {
      play(true);
    } else {
      mutedByUser.current = true;
      element.muted = true;
      setMuted(true);
      play(false);
    }
  }

  const reportConnectionError = useCallback(
    async (reason: Error, current: number) => {
      const revision = streamRevision.current;
      const controller = new AbortController();
      const timeout = window.setTimeout(() => controller.abort(), 5000);
      try {
        while (!controller.signal.aborted && current === generation.current && revision === streamRevision.current) {
          const response = await post("/api/session", {}, controller.signal);
          if (response.status === 401) {
            if (current === generation.current && revision === streamRevision.current) unauthorized();
            return;
          }
          if (!response.ok) throw new Error(`HTTP ${response.status}`);
          const status = await sessionStatus(response);
          if (current !== generation.current || revision !== streamRevision.current) return;
          if (status.locked) {
            showLock();
            return;
          }
          if (controller.signal.aborted) break;
          if (streamIdentity.current && status.switchedStreamIds.includes(streamIdentity.current)) {
            streamSwitched();
            setAvailable(status.available);
            return;
          }
          if (!status.available) {
            const notice = endNoticeKey(status.endReason);
            if (notice) {
              disconnect();
              setAvailable(false);
              setEndNotice(t(notice));
              setScreen("library");
              return;
            }
            break;
          }
          await new Promise<void>((resolve) => window.setTimeout(resolve, 200));
        }
      } catch (checkError) {
        if (!controller.signal.aborted)
          console.error("Failed to check the remote stream after disconnect:", checkError);
      } finally {
        window.clearTimeout(timeout);
      }
      if (current === generation.current && revision === streamRevision.current) {
        setConnectionError(`${t("remote.connectionError")}: ${reason.message}`);
      }
    },
    [disconnect, showLock, streamSwitched, t, unauthorized],
  );

  const connect = useCallback(() => {
    if (connection.current) return;
    streamIdentity.current = null;
    setError("");
    setInputError("");
    setConnectionError("");
    setEndNotice("");
    setPlaybackError("");
    setConnecting(true);
    const current = ++generation.current;
    const audio = resumeAudio.current;
    resumeAudio.current = null;
    // A dropped connection that does not recover is replaced once; a new one that never connects is given up.
    const watchStall = (dropped: boolean) => {
      window.clearTimeout(stallTimer.current);
      stallTimer.current = window.setTimeout(() => {
        if (current !== generation.current) return;
        if (dropped) {
          void recheckStream();
        } else {
          disconnect();
          setConnectionError(t("remote.connectionStalled"));
        }
      }, CONNECTION_STALL_MS);
    };
    watchStall(false);
    try {
      const media = new MediaStream();
      stream.current = media;
      setMuted(true);
      if (audio === "muted") {
        mutedByUser.current = true;
        audioPromptOffered.current = true;
      }
      if (video.current) {
        video.current.muted = true;
        video.current.srcObject = media;
      }
      connection.current = connectRemote({
        onTrack(track) {
          if (current !== generation.current) return;
          media.addTrack(track);
          // A connection that does not resume one keeps the audio as this browser's setting says.
          play(audio === "enabled" || (audio === null && autoEnableAudio.current), audio === null);
        },
        onConnectionState(state) {
          if (current !== generation.current) return;
          if (state === "connected") {
            window.clearTimeout(stallTimer.current);
            setConnecting(false);
            setConnected(true);
          } else if (state === "closed") {
            window.clearTimeout(stallTimer.current);
            connection.current = null;
            clearMedia();
            setConnecting(false);
            setConnected(false);
            setInputReady(false);
            setControlChannel(false);
            setPlaybackError("");
            void exitDisplay();
          } else if (state === "disconnected") {
            watchStall(true);
            setConnected(false);
            setConnecting(true);
          }
        },
        onInputState(available) {
          if (current === generation.current) {
            if (!available) controls.current?.cancel(false);
            setInputReady(available);
          }
        },
        onControlChannel(available) {
          if (current === generation.current) setControlChannel(available);
        },
        onDialog(next) {
          if (current !== generation.current) return;
          const previous = dialogState.current;
          if (
            previous?.view !== next.view ||
            (next.status !== "image" && next.status !== "game") ||
            (next.status === "image" && previous?.image !== next.image)
          ) {
            controls.current?.cancel();
            dialogView.current = null;
          }
          dialogState.current = next;
          setDialog(next);
        },
        onStreamIdentity(id) {
          if (current === generation.current) streamIdentity.current = id;
        },
        onStreamSwitched() {
          if (current === generation.current) streamSwitched();
        },
        onInputResult(result) {
          if (current !== generation.current) return;
          if (result.ok) {
            if (result.action && result.action !== "up") setInputError("");
          } else {
            controls.current?.cancel();
            if (result.error === "control_reserved") {
              setError(t("remote.controlReserved"));
              return;
            }
            if (result.error === "not_controller") {
              setInputReady(false);
              return;
            }
            if (result.error === "stale_view") return;
            if (result.error === "restore_failed") {
              setInputError(t("remote.restoreWindowError"));
              return;
            }
            const focusErrors = [
              "pc_locked",
              "foreground_request_denied",
              "foreground_activation_timeout",
              "foreground_lost",
              "foreground_mouse_busy",
              "foreground_cursor_unavailable",
              "foreground_input_failed",
            ];
            const detail =
              result.error && focusErrors.includes(result.error)
                ? t(`remote.focusErrors.${result.error}`)
                : (result.error ?? "");
            setInputError(`${t("remote.inputError")}: ${detail}`);
          }
        },
        onError(reason) {
          if (current === generation.current) void reportConnectionError(reason, current);
        },
      });
    } catch (reason) {
      window.clearTimeout(stallTimer.current);
      clearMedia();
      setConnecting(false);
      setConnectionError(
        `${t("remote.connectionError")}: ${reason instanceof Error ? reason.message : String(reason)}`,
      );
    }
  }, [clearMedia, disconnect, exitDisplay, play, recheckStream, reportConnectionError, streamSwitched, t]);

  useEffect(() => {
    if (!connectAfterStart || !available || registration !== "ready") return;
    setConnectAfterStart(false);
    connect();
  }, [available, connect, connectAfterStart, registration]);

  function pointerInput(event: PointerEvent<HTMLVideoElement>): PointerInput {
    const image = dialogState.current?.status === "image" ? dialogImage.current : null;
    const position = videoPosition(event.currentTarget, event.clientX, event.clientY, image);
    return {
      id: event.pointerId,
      kind: event.pointerType,
      button: event.button,
      x: event.clientX,
      y: event.clientY,
      position,
      blackBar:
        blackBarClick && !position
          ? blackBarPosition(event.currentTarget, event.clientX, event.clientY, blackBarTarget, savedPoint, image)
          : null,
    };
  }

  function pointerDown(event: PointerEvent<HTMLVideoElement>) {
    if (pickingBlackBarPoint) {
      if (event.button !== 0) return;
      event.preventDefault();
      const point = videoPosition(event.currentTarget, event.clientX, event.clientY);
      if (!point || !streamGame) return;
      updateSettings(({ blackBarPoints: points }) => ({
        blackBarPoints: { ...points, [streamGame.gameId]: { ...point, title: streamGame.title } },
      }));
      setPickingBlackBarPoint(false);
      // The settings are unreachable behind an expanded or fullscreen display, so stay on the stream then.
      if (displayMode === "normal") setSettingsOpen(true);
      return;
    }
    if (displayMode !== "normal" && event.pointerType === "mouse" && event.button === 1) {
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      clearMiddlePress();
      const { pointerId, clientX, clientY } = event;
      middlePress.current = {
        id: pointerId,
        x: clientX,
        y: clientY,
        timer: window.setTimeout(() => {
          middlePress.current = null;
          void exitDisplay();
        }, 600),
      };
      return;
    }
    if (event.pointerType === "touch") {
      if (displayMode === "normal" && !inputReady) return;
      touches.current.add(event.pointerId);
      if (displayMode !== "normal" || inputReady) event.currentTarget.setPointerCapture(event.pointerId);
      // The page-wide listener handles three-finger gestures and suppresses their touches.
      if (suppressTouches.current) return;
    }
    if (!inputReady || (event.button !== 0 && !(event.pointerType === "mouse" && event.button === 2))) return;
    event.preventDefault();
    if (event.pointerType !== "touch") event.currentTarget.setPointerCapture(event.pointerId);
    controls.current?.down(pointerInput(event));
  }

  function pointerMove(event: PointerEvent<HTMLVideoElement>) {
    if (pickingBlackBarPoint) return;
    const middle = middlePress.current;
    if (middle?.id === event.pointerId) {
      if (Math.hypot(event.clientX - middle.x, event.clientY - middle.y) > 10) clearMiddlePress();
      return;
    }
    if (!suppressTouches.current) {
      controls.current?.move(pointerInput(event), inputReady && mouseHover && event.buttons === 0, reverseSwipe);
    }
  }

  function pointerUp(event: PointerEvent<HTMLVideoElement>, cancelled = false) {
    if (middlePress.current?.id === event.pointerId) {
      clearMiddlePress();
      return;
    }
    if (event.pointerType === "touch") {
      touches.current.delete(event.pointerId);
      if (suppressTouches.current) {
        // A three-finger tap releases the suppression only once fingers outside the video are lifted too.
        if (touches.current.size === 0 && !threeFingerGesture.current) suppressTouches.current = false;
        return;
      }
    }
    controls.current?.up(pointerInput(event), cancelled);
  }

  function expandDisplay() {
    displayRequest.current++;
    controls.current?.cancel();
    setDisplayError("");
    setDisplayMode("expanded");
  }

  async function togglePictureInPicture() {
    const element = video.current;
    if (!element) return;
    if (homeScreenApp) {
      setDisplayError(t("remote.pictureInPictureHomeScreen"));
      return;
    }
    setDisplayError("");
    const webkit = element as WebKitPresentationVideo;
    try {
      if (document.pictureInPictureEnabled && element.requestPictureInPicture) {
        if (document.pictureInPictureElement) await document.exitPictureInPicture();
        else await element.requestPictureInPicture();
      } else if (webkitPictureInPicture(element)) {
        webkit.webkitSetPresentationMode?.(
          webkit.webkitPresentationMode === "picture-in-picture" ? "inline" : "picture-in-picture",
        );
      } else {
        setDisplayError(t("remote.pictureInPictureUnavailable"));
      }
    } catch (reason) {
      console.error("Failed to toggle picture-in-picture:", reason);
      setDisplayError(t("remote.pictureInPictureError"));
    }
  }

  async function fullscreenDisplay(fallbackToExpanded = false) {
    const element = display.current;
    if (!element || !element.requestFullscreen) {
      if (fallbackToExpanded) expandDisplay();
      else setDisplayError(t("remote.fullscreenUnavailable"));
      return;
    }
    controls.current?.cancel();
    setDisplayError("");
    const current = generation.current;
    const request = ++displayRequest.current;
    try {
      await element.requestFullscreen();
      if (request !== displayRequest.current || current !== generation.current || !availableRef.current)
        await exitDisplay();
      else setDisplayMode("fullscreen");
    } catch (reason) {
      if (request !== displayRequest.current) return;
      // Automatic requests can arrive after the user's tap stops counting as activation, so use the in-page view instead.
      // In Primula's window, the window fills the screen around it, which looks the same as fullscreen.
      if (fallbackToExpanded) {
        expandDisplay();
        if (streamOnly && !windowFullscreen.current) {
          windowFullscreen.current = true;
          requestWindowFullscreen(true);
        }
      } else {
        console.error("Failed to enter fullscreen:", reason);
        setDisplayError(t("remote.fullscreenError"));
      }
    }
  }

  // Returns whether a gesture set to the mode can open a display now; with run, also opens it.
  function openGestureDisplay(mode: AutoDisplay, run: boolean) {
    if (screen !== "stream" || panelOpen || mode === "none" || !available || (!connecting && !connected)) return false;
    if (!run) return true;
    // The touch or press is still a user activation here, so the fullscreen request is allowed.
    if (mode === "fullscreen") void fullscreenDisplay(true);
    else expandDisplay();
    return true;
  }

  // Returns whether a three-finger gesture applies now; with run, also exits the expanded view or fullscreen, or in the
  // normal view switches to the display the setting chooses.
  threeFingerAction.current = (run) => {
    if (displayMode !== "normal") {
      if (run) void exitDisplay();
      return true;
    }
    return openGestureDisplay(threeFingerDisplay, run);
  };
  openDisplayByMiddleHold.current = () => {
    if (displayMode === "normal") openGestureDisplay(middleHoldDisplay, true);
  };

  useEffect(() => {
    // Capture phase runs before the video's handler, so the third touch on the video is suppressed instead of sent.
    const clearPageMiddlePress = () => {
      if (pageMiddlePress.current) window.clearTimeout(pageMiddlePress.current.timer);
      pageMiddlePress.current = null;
    };
    const down = (event: globalThis.PointerEvent) => {
      if (event.pointerType === "mouse" && event.button === 1) {
        clearPageMiddlePress();
        // In the expanded view or fullscreen the video's own long press exits instead.
        if (displayModeRef.current !== "normal" || latestSettings.current.middleHoldDisplay === "none") return;
        event.preventDefault();
        const { pointerId, clientX, clientY } = event;
        pageMiddlePress.current = {
          id: pointerId,
          x: clientX,
          y: clientY,
          timer: window.setTimeout(() => {
            pageMiddlePress.current = null;
            openDisplayByMiddleHold.current();
          }, 600),
        };
        return;
      }
      if (event.pointerType !== "touch") return;
      pageTouches.current.add(event.pointerId);
      const gesture = threeFingerGesture.current;
      if (gesture) {
        gesture.fingers = Math.max(gesture.fingers, pageTouches.current.size);
        event.preventDefault();
        return;
      }
      if (suppressTouches.current) return;
      if (pageTouches.current.size === 3 && threeFingerAction.current(false)) {
        event.preventDefault();
        suppressTouches.current = true;
        // Four- and five-finger system gestures, such as the iPad app switcher, put their fingers down together, so three
        // fingers held this long are a three-finger gesture.
        const gesture = { fingers: 3, ended: false, timer: 0 };
        gesture.timer = window.setTimeout(() => {
          if (gesture.ended || gesture.fingers !== 3 || pageTouches.current.size !== 3) return;
          gesture.ended = true;
          threeFingerAction.current(true);
        }, THREE_FINGER_HOLD_MS);
        threeFingerGesture.current = gesture;
        controls.current?.cancel();
      }
    };
    const move = (event: globalThis.PointerEvent) => {
      const middle = pageMiddlePress.current;
      if (
        middle?.id === event.pointerId &&
        ((event.buttons & 4) === 0 || Math.hypot(event.clientX - middle.x, event.clientY - middle.y) > 10)
      )
        clearPageMiddlePress();
    };
    // Bubble phase runs after the video's handler, so its last release still sees the suppression.
    const up = (event: globalThis.PointerEvent) => {
      if (pageMiddlePress.current?.id === event.pointerId) clearPageMiddlePress();
      if (event.pointerType !== "touch") return;
      pageTouches.current.delete(event.pointerId);
      const gesture = threeFingerGesture.current;
      // The system takes over four- and five-finger gestures and cancels the touches.
      if (gesture && event.type === "pointercancel") gesture.ended = true;
      if (pageTouches.current.size > 0) return;
      suppressTouches.current = false;
      threeFingerGesture.current = null;
      if (!gesture) return;
      window.clearTimeout(gesture.timer);
      // A fourth finger may still follow the third, so a quick tap acts only once every finger is released.
      if (gesture.fingers === 3 && !gesture.ended) threeFingerAction.current(true);
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("pointermove", move, true);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    window.addEventListener("blur", clearPageMiddlePress);
    return () => {
      clearPageMiddlePress();
      window.removeEventListener("pointermove", move, true);
      window.removeEventListener("blur", clearPageMiddlePress);
      if (threeFingerGesture.current) window.clearTimeout(threeFingerGesture.current.timer);
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
    };
  }, []);

  useEffect(() => {
    if (screen !== "stream") {
      pendingAutoDisplay.current = false;
      return;
    }
    if (!pendingAutoDisplay.current || panelOpen || !available || (!connecting && !connected) || !display.current)
      return;
    pendingAutoDisplay.current = false;
    if (displayMode !== "normal" || autoDisplay === "none") return;
    if (autoDisplay === "fullscreen") void fullscreenDisplay(true);
    else expandDisplay();
  });

  useEffect(() => {
    if (streamOnly) storeStreamOnly();
  }, [streamOnly]);

  // Primula's window has nothing else to show once its stream ends, unless it starts again meanwhile.
  useEffect(() => {
    if (!streamOnly || !endNotice) return;
    const timer = window.setTimeout(requestWindowClose, STREAM_END_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [streamOnly, endNotice]);

  useEffect(() => {
    if (displayMode === "expanded" || !windowFullscreen.current) return;
    windowFullscreen.current = false;
    requestWindowFullscreen(false);
  }, [displayMode]);

  useEffect(() => {
    if (!reopenStream.current || registration !== "ready" || !available || screen !== "library") return;
    reopenStream.current = false;
    setSettingsOpen(false);
    // Loading the page again does not start the stream, so it keeps the display the user left, without the automatic
    // one; the reload button is reachable only outside the expanded view and fullscreen.
    setScreen("stream");
    connect();
  }, [registration, available, screen, connect]);

  const canPickBlackBarPoint = screen === "stream" && available && connected && streamGame !== null;
  useEffect(() => {
    if (!canPickBlackBarPoint || panelOpen) setPickingBlackBarPoint(false);
  }, [canPickBlackBarPoint, panelOpen]);

  function startPickingBlackBarPoint() {
    controls.current?.cancel();
    setSettingsOpen(false);
    setPickingBlackBarPoint(true);
  }

  return (
    <main>
      <div inert={displayMode !== "normal" ? true : undefined}>
        <header className="remote-header">
          <h1>
            <span className="remote-title-full">{t("remote.title")}</span>
            <span className="remote-title-short" aria-hidden="true">
              {t("remote.shortTitle")}
            </span>
          </h1>
          <div className="remote-header-actions">
            {registration === "ready" && screen === "library" && available && (
              <button
                type="button"
                className="remote-icon-button remote-stream-button"
                onClick={() => {
                  setSettingsOpen(false);
                  setAlbum(null);
                  pendingAutoDisplay.current = true;
                  setScreen("stream");
                  connect();
                }}
                aria-label={t("remote.openStream")}
                title={t("remote.openStream")}
              >
                <Radio aria-hidden="true" />
                <span className="remote-stream-button-dot" aria-hidden="true" />
              </button>
            )}
            <button
              type="button"
              className="remote-icon-button"
              onClick={() => window.location.reload()}
              aria-label={t("remote.reloadPage")}
              title={t("remote.reloadPage")}
            >
              <RotateCw aria-hidden="true" />
            </button>
            {registration === "ready" && lockable && (
              <button
                type="button"
                className="remote-icon-button"
                onClick={() => lockNow()}
                aria-label={t("remote.lock")}
                title={t("remote.lock")}
              >
                <Lock aria-hidden="true" />
              </button>
            )}
            {registration === "ready" && (
              <button
                type="button"
                className="remote-icon-button"
                aria-pressed={album !== null}
                onClick={() => {
                  setSettingsOpen(false);
                  setAlbum((open) =>
                    open
                      ? null
                      : {
                          games: remoteGames.current?.albumGames() ?? [],
                          // The stream shows the streamed game's screenshots alone.
                          target:
                            screen === "stream" && streamGame
                              ? { gameId: streamGame.gameId, title: streamGame.title }
                              : null,
                        },
                  );
                }}
                aria-label={t("remote.album.title")}
                title={t("remote.album.title")}
              >
                <Images aria-hidden="true" />
              </button>
            )}
            {registration === "ready" && (
              <button
                type="button"
                className="remote-icon-button"
                aria-pressed={settingsOpen}
                onClick={() => {
                  setAlbum(null);
                  setSettingsOpen((open) => !open);
                }}
                aria-label={t("remote.settings")}
                title={t("remote.settings")}
              >
                <Settings aria-hidden="true" />
              </button>
            )}
          </div>
        </header>
        {error && <p role="alert">{error}</p>}
        {inputError && <p role="alert">{inputError}</p>}
        {connectionError && <p role="alert">{connectionError}</p>}
        {playbackError && <p role="alert">{t(`remote.${playbackError}`)}</p>}
        {sessionError && <p role="alert">{sessionError}</p>}
        {endNotice && <p role="status">{endNotice}</p>}
        {gameExit.notice && <p role="status">{gameExit.notice}</p>}
        {displayError && displayMode === "normal" && <p role="alert">{displayError}</p>}
        {registration === "checking" && <p>{t("remote.checking")}</p>}
        {registration === "error" && <button onClick={() => void checkSession()}>{t("remote.retry")}</button>}
        {registration === "locked" && (
          <LockScreen
            autoUnlock={autoUnlock}
            registrationOpen={passkeyRegistration}
            onUnlocked={unlocked}
            onUnauthorized={unauthorized}
          />
        )}
        {registration === "pair" && (
          <form onSubmit={(event) => void pair(event)}>
            <h2>{t("remote.pairTitle")}</h2>
            <label>
              {t("remote.deviceName")}
              <input
                value={name}
                onChange={(event) => setName(event.target.value)}
                required
                maxLength={128}
                autoComplete="off"
              />
            </label>
            <label>
              {t("remote.pin")}
              <input
                value={pin}
                onChange={(event) => setPin(event.target.value)}
                required
                pattern="[0-9]{6}"
                inputMode="numeric"
                maxLength={6}
                autoComplete="off"
              />
            </label>
            <button disabled={busy}>{t("remote.pair")}</button>
          </form>
        )}
        {registration === "ready" && passkeyRegistration && (
          <section className="remote-lock">
            <h2>{t("remote.registerPasskeyTitle")}</h2>
            <p>{t("remote.registerPasskeyDescription")}</p>
            <RegisterPasskey onRegistered={unlocked} onUnauthorized={unauthorized} />
          </section>
        )}
        {registration === "ready" && (
          <>
            <RemoteSettingsPanel
              open={settingsOpen}
              onClose={() => setSettingsOpen(false)}
              settings={settings}
              onChange={updateSettings}
              cancelInput={() => controls.current?.cancel()}
              canFullscreen={canFullscreen}
              canAutoEnableAudio={canAutoEnableAudio}
              canMixAudio={canMixAudio}
              unavailableFeatures={unavailableFeatures}
              streamGame={streamGame}
              canPickBlackBarPoint={canPickBlackBarPoint}
              onPickBlackBarPoint={startPickingBlackBarPoint}
            />
            <RemoteAlbum
              open={album !== null}
              games={album?.games ?? []}
              target={album?.target ?? null}
              request={remoteActionRequest}
              onClose={() => setAlbum(null)}
            />
            <div hidden={panelOpen || screen !== "library"}>
              <RemoteGames
                ref={remoteGames}
                visible={!panelOpen && screen === "library" && !streamOnly}
                listHidden={streamOnly}
                available={available}
                onStreamChanged={streamChanged}
                onStreamReady={streamReady}
                onUnauthorized={unauthorized}
                onLocked={() => showLock()}
                streamQuality={settings.streamQuality}
              />
            </div>
            <div hidden={panelOpen || screen !== "stream"}>
              <div className="remote-stream-bar">
                {/* Primula's own list is where another game is chosen. */}
                {!streamOnly && (
                  <button
                    className="remote-icon-button"
                    disabled={stopBusy}
                    aria-label={t("remote.backToGames")}
                    title={t("remote.backToGames")}
                    onClick={() => {
                      disconnect();
                      setScreen("library");
                    }}
                  >
                    <ArrowLeft aria-hidden="true" />
                  </button>
                )}
                {available && (
                  <p
                    role="status"
                    className="remote-stream-state"
                    data-state={connected ? "connected" : connecting ? "connecting" : "disconnected"}
                  >
                    <span className="remote-stream-state-dot" aria-hidden="true" />
                    {t(connected ? "remote.connected" : connecting ? "remote.connecting" : "remote.disconnected")}
                  </p>
                )}
                {available && controlChannel && !inputReady && (
                  <button className="remote-stream-primary" onClick={takeControl}>
                    <Hand aria-hidden="true" />
                    {t("remote.takeControl")}
                  </button>
                )}
                {available && (
                  <div className="remote-stream-group remote-stream-danger">
                    <button onClick={() => void stopStream()} disabled={stopBusy || gameExit.busy}>
                      <Square aria-hidden="true" />
                      <span>{t("remote.stopStream")}</span>
                    </button>
                    <button disabled={gameExit.busy || stopBusy} onClick={() => void gameExit.prepare()}>
                      <Power aria-hidden="true" />
                      <span>{t("remote.exitGame")}</span>
                    </button>
                  </div>
                )}
              </div>
              <div className="remote-stream-actions">
                {available && (
                  <div className="remote-stream-group">
                    <button
                      aria-label={t("remote.expand")}
                      title={t("remote.expand")}
                      onClick={expandDisplay}
                      disabled={!connecting && !connected}
                    >
                      <Maximize2 aria-hidden="true" />
                      <span>{t("remote.expandShort")}</span>
                    </button>
                    {!(hideUnavailableButtons && !canFullscreen) && (
                      <button
                        // iOS has no fullscreen, so the button looks unavailable but explains what to use instead.
                        aria-disabled={appleMobile || undefined}
                        onClick={() =>
                          appleMobile ? setDisplayError(t("remote.fullscreenUseExpand")) : void fullscreenDisplay()
                        }
                        disabled={!connecting && !connected}
                        title={appleMobile ? t("remote.fullscreenNotSupported") : undefined}
                      >
                        <Fullscreen aria-hidden="true" />
                        <span>{t("remote.fullscreen")}</span>
                      </button>
                    )}
                    {canPictureInPicture && !(hideUnavailableButtons && homeScreenApp) && (
                      <button
                        aria-label={t(pictureInPicture ? "remote.exitPictureInPicture" : "remote.pictureInPicture")}
                        title={t(pictureInPicture ? "remote.exitPictureInPicture" : "remote.pictureInPicture")}
                        aria-pressed={pictureInPicture}
                        className={pictureInPicture ? "remote-stream-active" : undefined}
                        // Home Screen web apps cannot use picture-in-picture, so the button looks unavailable but
                        // explains that Safari can.
                        aria-disabled={homeScreenApp || undefined}
                        onClick={() => void togglePictureInPicture()}
                        disabled={!connected}
                      >
                        <PictureInPicture2 aria-hidden="true" />
                        <span aria-hidden="true">{t("remote.pictureInPictureShort")}</span>
                      </button>
                    )}
                    <button
                      aria-label={t(muted ? "remote.unmute" : "remote.mute")}
                      title={t(muted ? "remote.unmute" : "remote.mute")}
                      className={muted ? "remote-stream-active" : undefined}
                      onClick={toggleMute}
                      disabled={!connecting && !connected}
                    >
                      {muted ? <VolumeX aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
                      <span aria-hidden="true">{t("remote.mute")}</span>
                    </button>
                    <button
                      title={t("remote.hostVolume.title")}
                      onClick={() => {
                        setCaptureNotice(null);
                        setHostVolumeOpen((open) => !open);
                      }}
                      disabled={!connected}
                      aria-pressed={hostVolumeOpen}
                    >
                      <SlidersHorizontal aria-hidden="true" />
                      <span>{t("remote.hostVolume.short")}</span>
                    </button>
                    <ScreenshotButton request={remoteActionRequest} disabled={!connected} onError={setDisplayError} />
                    <button
                      onClick={() => setTextInputOpen((open) => !open)}
                      disabled={!inputReady}
                      aria-pressed={textInputOpen}
                    >
                      <Keyboard aria-hidden="true" />
                      <span>{t("remote.textInput")}</span>
                    </button>
                    {menuBar && (
                      <button
                        onClick={() => setMenuBarOpen((open) => !open)}
                        disabled={!inputReady}
                        aria-pressed={menuBarOpen}
                      >
                        <Menu aria-hidden="true" />
                        <span>{t("remote.menuBar.short")}</span>
                      </button>
                    )}
                  </div>
                )}
                <div className="remote-stream-group">
                  {available &&
                    (!connecting && !connected ? (
                      <button onClick={connect}>
                        <Plug aria-hidden="true" />
                        <span>{t("remote.connect")}</span>
                      </button>
                    ) : (
                      <button onClick={disconnect}>
                        <Unplug aria-hidden="true" />
                        <span>{t("remote.disconnect")}</span>
                      </button>
                    ))}
                  {available && playbackError === "playError" && (
                    <button
                      aria-label={t("remote.retryPlayback")}
                      title={t("remote.retryPlayback")}
                      onClick={() => play(false)}
                      disabled={!connecting && !connected}
                    >
                      <Play aria-hidden="true" />
                      <span>{t("remote.retryPlaybackShort")}</span>
                    </button>
                  )}
                  <button disabled={stopBusy || rechecking} onClick={() => void recheckStream()}>
                    <RefreshCw aria-hidden="true" />
                    <span>{t("remote.reconnect")}</span>
                  </button>
                  {available && (
                    <>
                      <button
                        aria-label={t(showStreamStats ? "remote.hideStreamStats" : "remote.showStreamStats")}
                        title={t(showStreamStats ? "remote.hideStreamStats" : "remote.showStreamStats")}
                        aria-pressed={showStreamStats}
                        onClick={() => setShowStreamStats((show) => !show)}
                      >
                        <Activity aria-hidden="true" />
                        <span>{t("remote.streamStatsShort")}</span>
                      </button>
                      <button
                        aria-label={
                          streamGame?.quality
                            ? t("remote.switchStreamQuality", {
                                quality: t(`remote.streamQualities.${otherQuality(streamGame.quality)}`),
                              })
                            : t("remote.streamQuality")
                        }
                        title={
                          streamGame?.quality
                            ? t("remote.switchStreamQuality", {
                                quality: t(`remote.streamQualities.${otherQuality(streamGame.quality)}`),
                              })
                            : undefined
                        }
                        onClick={restartWithOtherQuality}
                        disabled={!streamGame?.quality || stopBusy || gameExit.busy}
                      >
                        <Gauge
                          aria-hidden="true"
                          className={streamGame?.quality === "saver" ? "remote-gauge-low" : undefined}
                        />
                        <span aria-hidden="true">
                          {streamGame?.quality
                            ? t(`remote.streamQualities.${streamGame.quality}`)
                            : t("remote.streamQualityShort")}
                        </span>
                      </button>
                    </>
                  )}
                </div>
              </div>
              {/* Shown right below the toolbar so it stays visible in landscape, where the video fills the screen. */}
              {hostVolumeOpen && (
                <HostVolumePanel
                  request={remoteActionRequest}
                  onClose={() => setHostVolumeOpen(false)}
                  streamVolume={streamVolume}
                  onStreamVolumeChange={(percent) => updateSettings({ streamVolume: percent })}
                />
              )}
              {menuBarOpen && menuBar && inputReady && (
                <MenuBarPanel
                  items={menuBar}
                  onOpen={(index) => {
                    if (sendInput.current({ action: "openmenu", index })) setMenuBarOpen(false);
                  }}
                  onClose={() => setMenuBarOpen(false)}
                />
              )}
              {captureNotice && !hostVolumeOpen && (
                <section
                  className="remote-text-panel remote-volume-panel"
                  aria-label={t("remote.hostVolume.captureTitle")}
                >
                  {captureNoticeView(captureNotice)}
                </section>
              )}
              {wheelNoticeView && (
                <section className="remote-text-panel remote-volume-panel" aria-label={t("remote.wheelMissingTitle")}>
                  {wheelNoticeView}
                </section>
              )}
              {available && (
                <StreamHints
                  inputReady={inputReady}
                  controlChannel={controlChannel}
                  threeFingerDisplay={threeFingerDisplay}
                  middleHoldDisplay={middleHoldDisplay}
                  appleMobile={appleMobile}
                />
              )}
              {gameExit.target && (
                <GameExitDialog
                  target={gameExit.target}
                  onCancel={gameExit.cancel}
                  onExit={(force) => void gameExit.exit(force)}
                />
              )}
            </div>
          </>
        )}
      </div>
      {registration === "ready" && available && (
        <div
          hidden={panelOpen || screen !== "stream"}
          ref={display}
          className={`${displayMode === "expanded" ? "remote-display expanded" : "remote-display"}${keyboardFrame ? " keyboard" : ""}`}
          style={
            keyboardFrame
              ? {
                  top: keyboardFrame.top,
                  left: keyboardFrame.left,
                  width: keyboardFrame.width,
                  height: keyboardFrame.height,
                }
              : undefined
          }
        >
          {outsideInfo && hasInfo && <OutsideInfo showClock={settings.showClock} playtime={playtimeText} />}
          {/* The toolbar is out of view while expanded or fullscreen, so repeat the notice over the video. */}
          {(displayMode !== "normal" || keyboardFrame) && (captureNotice || wheelNoticeView) && (
            <div className="remote-display-error remote-capture-overlay">
              {captureNotice && captureNoticeView(captureNotice)}
              {wheelNoticeView}
            </div>
          )}
          {(displayMode !== "normal" || keyboardFrame) &&
            (displayError || error || inputError || connectionError || playbackError || sessionError) && (
              <div className="remote-display-error">
                {displayError && <p role="alert">{displayError}</p>}
                {error && <p role="alert">{error}</p>}
                {inputError && <p role="alert">{inputError}</p>}
                {connectionError && <p role="alert">{connectionError}</p>}
                {playbackError && <p role="alert">{t(`remote.${playbackError}`)}</p>}
                {playbackError === "playError" && (
                  <button onClick={() => play(false)} disabled={!connecting && !connected}>
                    {t("remote.retryPlayback")}
                  </button>
                )}
                {sessionError && <p role="alert">{sessionError}</p>}
              </div>
            )}
          {pickingBlackBarPoint && (
            <div className="remote-pick-banner" role="status">
              <p>{t("remote.pickBlackBarPointHint")}</p>
              <button type="button" onClick={() => setPickingBlackBarPoint(false)}>
                {t("remote.cancelPickBlackBarPoint")}
              </button>
            </div>
          )}
          <div className="remote-video-container">
            <video
              ref={video}
              aria-label={t("remote.video")}
              playsInline
              autoPlay
              onPointerDown={pointerDown}
              onPointerUp={(event) => pointerUp(event)}
              onPointerMove={pointerMove}
              onPointerCancel={(event) => pointerUp(event, true)}
              onLostPointerCapture={(event) => pointerUp(event, true)}
              onContextMenu={(event) => {
                if (inputReady) event.preventDefault();
              }}
            />
            {/* Before the dialog, which covers the clock and playtime along with the game. */}
            {connected && videoInfo !== "none" && hasInfo && (
              <StreamInfo
                video={video}
                overGame={videoInfo === "overlay"}
                size={settings.infoSize}
                showClock={settings.showClock}
                playtime={playtimeText}
              />
            )}
            {dialog && dialog.status !== "game" && (
              <div className="remote-dialog-overlay">
                {dialog.status === "minimized" ? (
                  <div className="remote-minimized">
                    <p role="status">{t("remote.gameMinimized")}</p>
                    {inputReady ? (
                      <button onClick={restoreWindow}>
                        <AppWindow aria-hidden="true" />
                        {t("remote.restoreWindow")}
                      </button>
                    ) : (
                      controlChannel && (
                        <>
                          <p>{t("remote.restoreWindowNeedsControl")}</p>
                          <button onClick={takeControl}>
                            <Hand aria-hidden="true" />
                            {t("remote.takeControl")}
                          </button>
                        </>
                      )
                    )}
                  </div>
                ) : dialog.status === "image" && dialog.image ? (
                  <>
                    <img
                      ref={dialogImage}
                      alt={t(dialog.menu ? "remote.gameMenu" : "remote.gameDialog")}
                      src={`data:image/png;base64,${dialog.image}`}
                      onLoad={() => {
                        if (dialogState.current?.view === dialog.view && dialogState.current.image === dialog.image) {
                          dialogView.current = dialog.view;
                          setError((message) => (message === t("remote.dialogUnavailable") ? "" : message));
                        }
                      }}
                      onError={() => {
                        if (dialogState.current?.view === dialog.view && dialogState.current.image === dialog.image) {
                          dialogView.current = null;
                          setError(t("remote.dialogUnavailable"));
                        }
                      }}
                    />
                    {dialog.menu && inputReady && (
                      <button className="remote-menu-close" onClick={() => sendInput.current({ action: "closemenu" })}>
                        <X aria-hidden="true" />
                        {t("remote.closeMenu")}
                      </button>
                    )}
                  </>
                ) : (
                  <p role="status">
                    {t(dialog.status === "pending" ? "remote.dialogLoading" : "remote.dialogUnavailable")}
                  </p>
                )}
              </div>
            )}
            {showStreamStats && (
              <StreamStats
                video={video}
                connection={connection}
                measuring={connected && screen === "stream" && available}
                quality={streamGame?.quality ?? null}
              />
            )}
          </div>
          {textInputOpen && (
            <TextInputPanel
              text={textInput}
              onTextChange={setTextInput}
              onSend={(input) => sendInput.current(input)}
              onClose={() => setTextInputOpen(false)}
            />
          )}
          {audioPrompt && (
            <AudioPromptDialog
              onContinueMuted={() => {
                mutedByUser.current = true;
                setAudioPrompt(false);
              }}
              onEnable={() => {
                setAudioPrompt(false);
                play(true);
              }}
            />
          )}
        </div>
      )}
    </main>
  );
}
