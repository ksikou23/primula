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
import {
  calculateReceivedBitrates,
  connectRemote,
  type ReceivedBitrates,
  type ReceivedMediaSample,
  type RemoteConnection,
  type RemoteDialog,
  type RemoteEditKey,
  type RemoteInput,
} from "./remoteConnection";
import { RemoteInputController, type PointerInput, type Position } from "./remoteInput";
import {
  HostVolumePanel,
  volumeNotice as findVolumeNotice,
  VolumeNotices,
  parseVolumeState,
  type VolumeNotice,
} from "./HostVolumePanel";
import { RemoteGames } from "./RemoteGames";
import {
  Activity,
  AppWindow,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Crosshair,
  Delete,
  Fullscreen,
  Hand,
  Keyboard,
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
  Trash2,
  Unplug,
  Volume2,
  VolumeX,
  X,
  type LucideIcon,
} from "lucide-react";

type Registration = "checking" | "pair" | "ready" | "error";
type DisplayMode = "normal" | "expanded" | "fullscreen";
const editKeys: { key: RemoteEditKey; Icon: LucideIcon | null }[] = [
  { key: "backspace", Icon: Delete },
  { key: "delete", Icon: null },
  { key: "left", Icon: ArrowLeft },
  { key: "up", Icon: ArrowUp },
  { key: "down", Icon: ArrowDown },
  { key: "right", Icon: ArrowRight },
];
type VideoInfo = { width: number; height: number; fps: number | null; fpsAvailable: boolean };
type AutoDisplay = "none" | "expanded" | "fullscreen";
// Where black-bar input goes in a game without a saved point.
type BlackBarTarget = "center" | "nearest";
// A black-bar point saved for one game, with the title it had when saved so the list can name it.
type BlackBarPoint = Position & { title: string | null };
type StreamGame = { gameId: string; title: string | null };
type RemoteSettings = {
  blackBarClick: boolean;
  blackBarTarget: BlackBarTarget;
  blackBarPoints: Record<string, BlackBarPoint>;
  mouseHover: boolean;
  reverseWheel: boolean;
  reverseSwipe: boolean;
  hideUnavailableButtons: boolean;
  autoDisplay: AutoDisplay;
  threeFingerDisplay: AutoDisplay;
  middleHoldDisplay: AutoDisplay;
};
type DisplaySettingKey = "autoDisplay" | "threeFingerDisplay" | "middleHoldDisplay";

const SETTINGS_STORAGE_KEY = "primula.remote.settings";
const THREE_FINGER_HOLD_MS = 500;
const AUTO_DISPLAYS: readonly AutoDisplay[] = ["none", "expanded", "fullscreen"];
const BLACK_BAR_TARGETS: readonly BlackBarTarget[] = ["center", "nearest"];
const DEFAULT_SETTINGS: RemoteSettings = {
  blackBarClick: true,
  blackBarTarget: "center",
  blackBarPoints: {},
  mouseHover: true,
  reverseWheel: false,
  reverseSwipe: false,
  hideUnavailableButtons: false,
  autoDisplay: "none",
  threeFingerDisplay: "none",
  middleHoldDisplay: "none",
};
const DISPLAY_SETTINGS: readonly DisplaySettingKey[] = ["autoDisplay", "threeFingerDisplay", "middleHoldDisplay"];

function kebab(value: string): string {
  return value.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
}

function storedPoints(value: unknown): Record<string, BlackBarPoint> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(
    Object.entries(value).flatMap(([gameId, point]): [string, BlackBarPoint][] => {
      if (!point || typeof point !== "object") return [];
      const { x, y, title } = point as Record<string, unknown>;
      return typeof x === "number" &&
        typeof y === "number" &&
        x >= 0 &&
        x <= 1 &&
        y >= 0 &&
        y <= 1 &&
        (title === null || typeof title === "string")
        ? [[gameId, { x, y, title }]]
        : [];
    }),
  );
}

function parseStreamGame(value: unknown): StreamGame | null {
  if (!value || typeof value !== "object" || !("gameId" in value) || !("title" in value)) {
    throw new Error("Invalid current game response");
  }
  const { gameId, title } = value;
  if (gameId === null) return null;
  if (typeof gameId !== "string" || (title !== null && typeof title !== "string")) {
    throw new Error("Invalid current game response");
  }
  return { gameId, title };
}

function loadSettings(): RemoteSettings {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(SETTINGS_STORAGE_KEY) ?? "null");
    if (value && typeof value === "object") {
      const stored = value as Record<string, unknown>;
      const flag = (key: Exclude<keyof RemoteSettings, DisplaySettingKey | "blackBarTarget" | "blackBarPoints">) =>
        typeof stored[key] === "boolean" ? stored[key] : DEFAULT_SETTINGS[key];
      const display = (key: DisplaySettingKey) =>
        AUTO_DISPLAYS.includes(stored[key] as AutoDisplay) ? (stored[key] as AutoDisplay) : DEFAULT_SETTINGS[key];
      return {
        blackBarClick: flag("blackBarClick"),
        blackBarTarget: BLACK_BAR_TARGETS.includes(stored.blackBarTarget as BlackBarTarget)
          ? (stored.blackBarTarget as BlackBarTarget)
          : DEFAULT_SETTINGS.blackBarTarget,
        blackBarPoints: storedPoints(stored.blackBarPoints),
        mouseHover: flag("mouseHover"),
        reverseWheel: flag("reverseWheel"),
        reverseSwipe: flag("reverseSwipe"),
        hideUnavailableButtons: flag("hideUnavailableButtons"),
        autoDisplay: display("autoDisplay"),
        threeFingerDisplay: display("threeFingerDisplay"),
        middleHoldDisplay: display("middleHoldDisplay"),
      };
    }
  } catch (reason) {
    console.error("Failed to read remote settings:", reason);
  }
  return DEFAULT_SETTINGS;
}

// iPadOS Safari reports a Mac user agent, so touch support distinguishes it from a Mac.
function isAppleMobile(): boolean {
  return (
    /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}

function fullscreenSupported(): boolean {
  return (
    !isAppleMobile() &&
    document.fullscreenEnabled === true &&
    typeof HTMLElement.prototype.requestFullscreen === "function"
  );
}

type WebKitPresentationVideo = HTMLVideoElement & {
  webkitSupportsPresentationMode?: (mode: string) => boolean;
  webkitSetPresentationMode?: (mode: string) => void;
  webkitPresentationMode?: string;
};

/** Safari on iOS offers picture-in-picture only through its own presentation mode. */
function webkitPictureInPicture(video: HTMLVideoElement): boolean {
  const element = video as WebKitPresentationVideo;
  return (
    typeof element.webkitSetPresentationMode === "function" &&
    element.webkitSupportsPresentationMode?.("picture-in-picture") === true
  );
}

/** Home Screen web apps on iOS report picture-in-picture as available, but requests fail (WebKit bug 303885). */
function appleMobileHomeScreenApp(): boolean {
  return (
    isAppleMobile() &&
    ((navigator as Navigator & { standalone?: boolean }).standalone === true ||
      window.matchMedia?.("(display-mode: standalone)").matches === true)
  );
}

function pictureInPictureSupported(): boolean {
  return (
    (document.pictureInPictureEnabled === true &&
      typeof HTMLVideoElement.prototype.requestPictureInPicture === "function") ||
    webkitPictureInPicture(document.createElement("video"))
  );
}

function saveSettings(settings: RemoteSettings) {
  try {
    localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch (reason) {
    console.error("Failed to save remote settings:", reason);
  }
}

// Maps a client point to coordinates relative to the shown image, which may fall outside 0 to 1 on a black bar.
function imagePoint(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  image?: HTMLImageElement | null,
): Position | null {
  const box = video.getBoundingClientRect();
  const sourceWidth = image ? image.naturalWidth : video.videoWidth;
  const sourceHeight = image ? image.naturalHeight : video.videoHeight;
  if (!sourceWidth || !sourceHeight || !box.width || !box.height) return null;
  const scale = Math.min(box.width / sourceWidth, box.height / sourceHeight);
  const width = sourceWidth * scale;
  const height = sourceHeight * scale;
  return {
    x: (clientX - box.left - (box.width - width) / 2) / width,
    y: (clientY - box.top - (box.height - height) / 2) / height,
  };
}

function videoPosition(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  image?: HTMLImageElement | null,
): Position | null {
  const point = imagePoint(video, clientX, clientY, image);
  return point && point.x >= 0 && point.x <= 1 && point.y >= 0 && point.y <= 1 ? point : null;
}

function blackBarPosition(
  video: HTMLVideoElement,
  clientX: number,
  clientY: number,
  target: BlackBarTarget,
  savedPoint: Position | null,
  image?: HTMLImageElement | null,
): Position | null {
  const box = video.getBoundingClientRect();
  const point = imagePoint(video, clientX, clientY, image);
  if (!point || clientX < box.left || clientX > box.right || clientY < box.top || clientY > box.bottom) return null;
  if (savedPoint) return savedPoint;
  if (target === "center") return { x: 0.5, y: 0.5 };
  return { x: Math.min(Math.max(point.x, 0), 1), y: Math.min(Math.max(point.y, 0), 1) };
}

async function post(path: string, body: object, signal?: AbortSignal): Promise<Response> {
  return fetch(path, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
}

async function streamAvailable(response: Response): Promise<boolean> {
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
    !("streamAvailable" in result) ||
    typeof result.streamAvailable !== "boolean"
  ) {
    throw new Error("Invalid remote session response");
  }
  return result.streamAvailable;
}

async function sessionStatus(response: Response): Promise<{
  available: boolean;
  endReason: "window_closed" | "stopped" | "switched" | "failed" | null;
  switchedStreamIds: string[];
}> {
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
    !("streamAvailable" in result) ||
    typeof result.streamAvailable !== "boolean" ||
    !("streamEndReason" in result) ||
    (result.streamEndReason !== null &&
      result.streamEndReason !== "window_closed" &&
      result.streamEndReason !== "stopped" &&
      result.streamEndReason !== "switched" &&
      result.streamEndReason !== "failed") ||
    !("switchedStreamIds" in result) ||
    !Array.isArray(result.switchedStreamIds) ||
    !result.switchedStreamIds.every((id: unknown) => typeof id === "string") ||
    (result.streamAvailable && result.streamEndReason !== null)
  ) {
    throw new Error("Invalid remote session response");
  }
  return {
    available: result.streamAvailable,
    endReason: result.streamEndReason,
    switchedStreamIds: result.switchedStreamIds,
  };
}

export function RemoteApp() {
  const { t } = useTranslation();
  const [registration, setRegistration] = useState<Registration>("checking");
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
  const [videoInfo, setVideoInfo] = useState<VideoInfo | null>(null);
  const [bitrates, setBitrates] = useState<ReceivedBitrates | null>(null);
  const [remoteAddress, setRemoteAddress] = useState<string | null | undefined>(undefined);
  const [statsError, setStatsError] = useState(false);
  const [initialSettings] = useState(loadSettings);
  const [blackBarClick, setBlackBarClick] = useState(initialSettings.blackBarClick);
  const [blackBarTarget, setBlackBarTarget] = useState(initialSettings.blackBarTarget);
  const [blackBarPoints, setBlackBarPoints] = useState(initialSettings.blackBarPoints);
  // The registered game being streamed, whose saved point black-bar input uses.
  const [streamGame, setStreamGame] = useState<StreamGame | null>(null);
  const savedGamePoint = streamGame ? blackBarPoints[streamGame.gameId] : undefined;
  const savedPoint = useMemo(
    () => (savedGamePoint ? { x: savedGamePoint.x, y: savedGamePoint.y } : null),
    [savedGamePoint],
  );
  // While set, the next press on the game screen chooses the black-bar point instead of reaching the game.
  const [pickingBlackBarPoint, setPickingBlackBarPoint] = useState(false);
  const [mouseHover, setMouseHover] = useState(initialSettings.mouseHover);
  const [reverseWheel, setReverseWheel] = useState(initialSettings.reverseWheel);
  const [reverseSwipe, setReverseSwipe] = useState(initialSettings.reverseSwipe);
  const [hideUnavailableButtons, setHideUnavailableButtons] = useState(initialSettings.hideUnavailableButtons);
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
  const [displaySettings, setDisplaySettings] = useState<Record<DisplaySettingKey, AutoDisplay>>(() => {
    const supported = (mode: AutoDisplay) => (mode === "fullscreen" && !canFullscreen ? "expanded" : mode);
    return {
      autoDisplay: supported(initialSettings.autoDisplay),
      threeFingerDisplay: supported(initialSettings.threeFingerDisplay),
      middleHoldDisplay: supported(initialSettings.middleHoldDisplay),
    };
  });
  const { autoDisplay, threeFingerDisplay, middleHoldDisplay } = displaySettings;
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [resetSettingsOpen, setResetSettingsOpen] = useState(false);
  const [gameExitTarget, setGameExitTarget] = useState<{ targetId: string; title: string | null } | null>(null);
  const [textInputOpen, setTextInputOpen] = useState(false);
  const [hostVolumeOpen, setHostVolumeOpen] = useState(false);
  const [menuBarOpen, setMenuBarOpen] = useState(false);
  const [captureNotice, setCaptureNotice] = useState<VolumeNotice | null>(null);
  const [textInput, setTextInput] = useState("");
  const [keyboardFrame, setKeyboardFrame] = useState<{
    top: number;
    left: number;
    width: number;
    height: number;
  } | null>(null);
  const [gameExitBusy, setGameExitBusy] = useState(false);
  const [gameExitNotice, setGameExitNotice] = useState("");
  // The stream end notice already tells the outcome, so drop the exit request notice whichever arrives first.
  useEffect(() => {
    if (endNotice && gameExitNotice) setGameExitNotice("");
  }, [endNotice, gameExitNotice]);
  const [stopBusy, setStopBusy] = useState(false);
  const [dialog, setDialog] = useState<RemoteDialog | null>(null);
  // Menus open only from the game itself, not over a dialog or another menu.
  const menuBar = dialog?.status === "game" && dialog.menuBar?.length ? dialog.menuBar : null;
  const display = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const dialogImage = useRef<HTMLImageElement>(null);
  const dialogView = useRef<number | null>(0);
  const dialogState = useRef<RemoteDialog | null>(null);
  const audioDialog = useRef<HTMLDialogElement>(null);
  const gameExitDialog = useRef<HTMLDialogElement>(null);
  const resetSettingsDialog = useRef<HTMLDialogElement>(null);
  const textInputField = useRef<HTMLInputElement>(null);
  const gameExitPending = useRef(false);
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
  const resumeWatchUntil = useRef(0);
  const resumeAudio = useRef<"enabled" | "muted" | null>(null);
  const lastAudio = useRef<"enabled" | "muted" | null>(null);
  const availableRef = useRef(available);
  availableRef.current = available;
  const sendInput = useRef<(input: RemoteInput) => boolean>(() => false);
  const controls = useRef<RemoteInputController | null>(null);
  const touches = useRef(new Set<number>());
  const suppressTouches = useRef(false);
  const pageTouches = useRef(new Set<number>());
  const threeFingerAction = useRef<(run: boolean) => boolean>(() => false);
  const openDisplayByMiddleHold = useRef<() => void>(() => {});
  const displayModeRef = useRef(displayMode);
  displayModeRef.current = displayMode;
  const latestDisplaySettings = useRef(displaySettings);
  latestDisplaySettings.current = displaySettings;
  const pageMiddlePress = useRef<{ id: number; x: number; y: number; timer: number } | null>(null);
  const threeFingerGesture = useRef<{ fingers: number; ended: boolean; timer: number } | null>(null);
  const middlePress = useRef<{ id: number; x: number; y: number; timer: number } | null>(null);
  if (!controls.current) controls.current = new RemoteInputController((input) => sendInput.current(input));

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
    resumeWatchUntil.current = 0;
    resumeAudio.current = null;
    setGameExitTarget(null);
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
  }, [clearMedia, exitDisplay]);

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

  useEffect(() => {
    saveSettings({
      blackBarClick,
      blackBarTarget,
      blackBarPoints,
      mouseHover,
      reverseWheel,
      reverseSwipe,
      hideUnavailableButtons,
      ...displaySettings,
    });
  }, [
    blackBarClick,
    blackBarTarget,
    blackBarPoints,
    mouseHover,
    reverseWheel,
    reverseSwipe,
    hideUnavailableButtons,
    displaySettings,
  ]);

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

  useEffect(() => {
    if (!connected || !("wakeLock" in navigator)) return;
    let lock: WakeLockSentinel | null = null;
    let pending = false;
    let disposed = false;
    const request = () => {
      if (pending || document.hidden || (lock && !lock.released)) return;
      pending = true;
      navigator.wakeLock
        .request("screen")
        .then((sentinel) => {
          if (disposed) void sentinel.release();
          else lock = sentinel;
        })
        .catch((reason: unknown) => {
          console.warn("Failed to keep the screen awake:", reason);
        })
        .finally(() => {
          pending = false;
        });
    };
    // The browser releases the lock while the page is hidden, so request it again on return.
    const visibility = () => {
      if (!document.hidden) request();
    };
    request();
    document.addEventListener("visibilitychange", visibility);
    return () => {
      disposed = true;
      document.removeEventListener("visibilitychange", visibility);
      if (lock && !lock.released) void lock.release();
    };
  }, [connected]);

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

  useLayoutEffect(() => {
    const dialog = audioDialog.current;
    if (!audioPrompt || !dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
    };
  }, [audioPrompt]);

  useLayoutEffect(() => {
    const dialog = resetSettingsDialog.current;
    if (!resetSettingsOpen || !dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
    };
  }, [resetSettingsOpen]);

  useLayoutEffect(() => {
    const dialog = gameExitDialog.current;
    if (!gameExitTarget || !dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
    };
  }, [gameExitTarget]);

  useLayoutEffect(() => {
    if (textInputOpen) textInputField.current?.focus();
  }, [textInputOpen]);

  // iOS Safari does not reliably scroll the field above the software keyboard, especially in landscape,
  // so pin the video and panel to the visible area while the keyboard covers the page.
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!textInputOpen || !viewport) return;
    let timer: number | undefined;
    const update = () => {
      const covered = document.documentElement.clientHeight - viewport.height;
      const next =
        viewport.scale <= 1.05 && covered > 80
          ? { top: viewport.offsetTop, left: viewport.offsetLeft, width: viewport.width, height: viewport.height }
          : null;
      setKeyboardFrame((current) =>
        current &&
        next &&
        current.top === next.top &&
        current.left === next.left &&
        current.width === next.width &&
        current.height === next.height
          ? current
          : next,
      );
    };
    const changed = () => {
      update();
      window.clearTimeout(timer);
      timer = window.setTimeout(update, 300);
    };
    update();
    viewport.addEventListener("resize", changed);
    viewport.addEventListener("scroll", changed);
    return () => {
      window.clearTimeout(timer);
      viewport.removeEventListener("resize", changed);
      viewport.removeEventListener("scroll", changed);
      setKeyboardFrame(null);
    };
  }, [textInputOpen]);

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
          setBlackBarPoints((points) => {
            const point = points[game.gameId];
            return point && point.title !== game.title
              ? { ...points, [game.gameId]: { ...point, title: game.title } }
              : points;
          });
      })
      .catch((reason: unknown) => {
        if (!cancelled) console.error("Failed to check the streamed game:", reason);
      });
    return () => {
      cancelled = true;
    };
  }, [connected]);

  // Keeps the iOS software keyboard open while editing keys or Send are pressed.
  const keepTextFocus = (event: { preventDefault: () => void }) => event.preventDefault();

  const submitTextInput = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const text = textInput.replace(/\p{Cc}/gu, "");
    if (!text || !sendInput.current({ action: "text", text })) return;
    setTextInput("");
  };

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

  const checkSession = useCallback(
    async (signal?: AbortSignal, background = false) => {
      if (!background) setRegistration("checking");
      setError("");
      setConnectionError("");
      setSessionError("");
      try {
        const response = await post("/api/session", {}, signal);
        if (signal?.aborted) return null;
        if (response.ok) {
          const status = await sessionStatus(response);
          if (signal?.aborted) return null;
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
    [t],
  );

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
        if (status.endReason === "window_closed" || status.endReason === "stopped" || status.endReason === "switched") {
          setEndNotice(
            t(
              status.endReason === "window_closed"
                ? "remote.windowClosed"
                : status.endReason === "switched"
                  ? "remote.streamSwitched"
                  : "remote.streamStopped",
            ),
          );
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
    const visibility = () => {
      if (document.hidden) leave();
      else resume();
    };
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("pagehide", leave);
    window.addEventListener("pageshow", resume);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("pagehide", leave);
      window.removeEventListener("pageshow", resume);
    };
  }, [available, connected, connecting, recheckStream, screen]);

  useEffect(() => {
    if (connected || Date.now() > resumeWatchUntil.current) return;
    resumeWatchUntil.current = 0;
    void recheckStream();
  }, [connected, recheckStream]);

  useEffect(() => {
    const controller = new AbortController();
    void checkSession(controller.signal);
    return () => {
      controller.abort();
      generation.current++;
      connection.current?.close();
      connection.current = null;
      clearMedia();
    };
  }, [checkSession, clearMedia]);

  useEffect(() => {
    if (registration !== "ready") return;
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
        const { available: canStream, endReason } = await sessionStatus(response);
        if (controller.signal.aborted) return;
        if (revision === streamRevision.current) {
          if (
            !canStream &&
            availableRef.current &&
            (endReason === "window_closed" || endReason === "stopped" || endReason === "switched")
          ) {
            setEndNotice(
              t(
                endReason === "window_closed"
                  ? "remote.windowClosed"
                  : endReason === "switched"
                    ? "remote.streamSwitched"
                    : "remote.streamStopped",
              ),
            );
            setConnectionError("");
            setScreen("library");
          }
          if (!canStream && connection.current) disconnect();
          if (
            !canStream &&
            availableRef.current &&
            endReason !== "window_closed" &&
            endReason !== "stopped" &&
            endReason !== "switched"
          ) {
            setConnectionError(t("remote.streamFailed"));
          }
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
    timer = window.setTimeout(() => void refresh(), 3000);
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [registration, disconnect, unauthorized, t]);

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
      if (response.status === 401) {
        unauthorized();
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
      if (revision === streamRevision.current) streamChanged(false);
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

  function reportGameExitError(reason: unknown) {
    console.error("Remote game exit failed:", reason);
    const code = reason instanceof Error ? reason.message : "";
    if (code === "unauthorized") return;
    const known = [
      "game_not_running",
      "game_exit_unavailable",
      "game_target_changed",
      "game_window_changed",
      "game_terminate_timeout",
      "unknown_outcome",
    ];
    setError(t(known.includes(code) ? `remote.gameErrors.${code}` : "remote.gameExitError"));
  }

  async function prepareGameExit() {
    if (gameExitPending.current) return;
    gameExitPending.current = true;
    setGameExitBusy(true);
    setGameExitNotice("");
    setError("");
    const current = generation.current;
    try {
      const value = await remoteActionRequest("/api/game/exit/prepare", {});
      if (current !== generation.current) return;
      if (
        !value ||
        typeof value !== "object" ||
        !("targetId" in value) ||
        typeof value.targetId !== "string" ||
        !("title" in value) ||
        (value.title !== null && typeof value.title !== "string")
      ) {
        throw new Error("Invalid game exit target");
      }
      setGameExitTarget({ targetId: value.targetId, title: value.title });
    } catch (reason) {
      if (current === generation.current) reportGameExitError(reason);
    } finally {
      gameExitPending.current = false;
      setGameExitBusy(false);
    }
  }

  async function exitGame(force: boolean) {
    if (!gameExitTarget || gameExitPending.current) return;
    const targetId = gameExitTarget.targetId;
    gameExitPending.current = true;
    setGameExitBusy(true);
    setGameExitTarget(null);
    setGameExitNotice("");
    setError("");
    try {
      await remoteActionRequest(force ? "/api/game/exit/terminate" : "/api/game/exit/close", { targetId });
      setGameExitNotice(t(force ? "remote.gameTerminated" : "remote.gameCloseRequested"));
    } catch (reason) {
      reportGameExitError(reason);
    } finally {
      gameExitPending.current = false;
      setGameExitBusy(false);
    }
  }

  const play = useCallback((enableAudio: boolean) => {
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
        !enableAudio &&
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
          if (controller.signal.aborted) break;
          if (streamIdentity.current && status.switchedStreamIds.includes(streamIdentity.current)) {
            streamSwitched();
            setAvailable(status.available);
            return;
          }
          if (!status.available) {
            if (
              status.endReason === "window_closed" ||
              status.endReason === "stopped" ||
              status.endReason === "switched"
            ) {
              disconnect();
              setAvailable(false);
              setEndNotice(
                t(
                  status.endReason === "window_closed"
                    ? "remote.windowClosed"
                    : status.endReason === "switched"
                      ? "remote.streamSwitched"
                      : "remote.streamStopped",
                ),
              );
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
    [disconnect, streamSwitched, t, unauthorized],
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
          play(audio === "enabled");
        },
        onConnectionState(state) {
          if (current !== generation.current) return;
          if (state === "connected") {
            setConnecting(false);
            setConnected(true);
          } else if (state === "closed") {
            connection.current = null;
            clearMedia();
            setConnecting(false);
            setConnected(false);
            setInputReady(false);
            setControlChannel(false);
            setPlaybackError("");
            void exitDisplay();
          } else if (state === "disconnected") {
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
      clearMedia();
      setConnecting(false);
      setConnectionError(
        `${t("remote.connectionError")}: ${reason instanceof Error ? reason.message : String(reason)}`,
      );
    }
  }, [clearMedia, exitDisplay, play, reportConnectionError, streamSwitched, t]);

  useEffect(() => {
    if (!connectAfterStart || !available || registration !== "ready") return;
    setConnectAfterStart(false);
    connect();
  }, [available, connect, connectAfterStart, registration]);

  useEffect(() => {
    setVideoInfo(null);
    const element = video.current;
    if (!showStreamStats || !connected || screen !== "stream" || !available || !element) return;

    const fpsAvailable = typeof element.requestVideoFrameCallback === "function";
    let active = true;
    let request: number | undefined;
    let latestFrames: number | undefined;
    let previousFrames: number | undefined;
    let previousTime: number | undefined;
    if (fpsAvailable) {
      const onFrame: VideoFrameRequestCallback = (now, metadata) => {
        if (!active) return;
        latestFrames = metadata.presentedFrames;
        if (previousFrames === undefined) {
          previousFrames = latestFrames;
          previousTime = now;
        }
        request = element.requestVideoFrameCallback(onFrame);
      };
      request = element.requestVideoFrameCallback(onFrame);
    }

    const update = () => {
      const now = performance.now();
      let fps: number | null = null;
      if (
        latestFrames !== undefined &&
        previousFrames !== undefined &&
        previousTime !== undefined &&
        now > previousTime
      ) {
        if (latestFrames >= previousFrames) fps = ((latestFrames - previousFrames) * 1000) / (now - previousTime);
        previousFrames = latestFrames;
        previousTime = now;
      }
      setVideoInfo({ width: element.videoWidth, height: element.videoHeight, fps, fpsAvailable });
    };
    update();
    const timer = window.setInterval(update, 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
      if (request !== undefined && typeof element.cancelVideoFrameCallback === "function") {
        element.cancelVideoFrameCallback(request);
      }
    };
  }, [showStreamStats, connected, screen, available]);

  useEffect(() => {
    setBitrates(null);
    setRemoteAddress(undefined);
    setStatsError(false);
    const current = connection.current;
    if (!showStreamStats || !connected || screen !== "stream" || !available || !current) return;
    let active = true;
    let timeout: number | undefined;
    let previous: ReceivedMediaSample[] | null = null;
    let errorReported = false;
    const sample = async () => {
      try {
        const next = await current.getReceivedStats();
        if (!active) return;
        setBitrates(previous ? calculateReceivedBitrates(previous, next.samples) : null);
        setRemoteAddress(next.remoteAddress);
        previous = next.samples;
        setStatsError(false);
        errorReported = false;
      } catch (reason) {
        if (!active) return;
        if (!errorReported) console.error("Failed to read stream statistics:", reason);
        errorReported = true;
        previous = null;
        setBitrates(null);
        setRemoteAddress(undefined);
        setStatsError(true);
      }
      if (active) timeout = window.setTimeout(() => void sample(), 1000);
    };
    void sample();
    return () => {
      active = false;
      window.clearTimeout(timeout);
    };
  }, [showStreamStats, connected, screen, available]);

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
      setBlackBarPoints((points) => ({ ...points, [streamGame.gameId]: { ...point, title: streamGame.title } }));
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
      if (fallbackToExpanded) expandDisplay();
      else {
        console.error("Failed to enter fullscreen:", reason);
        setDisplayError(t("remote.fullscreenError"));
      }
    }
  }

  // Returns whether a gesture set to the mode can open a display now; with run, also opens it.
  function openGestureDisplay(mode: AutoDisplay, run: boolean) {
    if (screen !== "stream" || settingsOpen || mode === "none" || !available || (!connecting && !connected))
      return false;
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
        if (displayModeRef.current !== "normal" || latestDisplaySettings.current.middleHoldDisplay === "none") return;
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
    if (!pendingAutoDisplay.current || settingsOpen || !available || (!connecting && !connected) || !display.current)
      return;
    pendingAutoDisplay.current = false;
    if (displayMode !== "normal" || autoDisplay === "none") return;
    if (autoDisplay === "fullscreen") void fullscreenDisplay(true);
    else expandDisplay();
  });

  const canPickBlackBarPoint = screen === "stream" && available && connected && streamGame !== null;
  const savedBlackBarPoints = Object.entries(blackBarPoints).sort(([, a], [, b]) =>
    (a.title ?? "").localeCompare(b.title ?? ""),
  );

  function deleteBlackBarPoint(gameId: string) {
    controls.current?.cancel();
    setBlackBarPoints((points) => Object.fromEntries(Object.entries(points).filter(([id]) => id !== gameId)));
  }
  useEffect(() => {
    if (!canPickBlackBarPoint || settingsOpen) setPickingBlackBarPoint(false);
  }, [canPickBlackBarPoint, settingsOpen]);

  function startPickingBlackBarPoint() {
    controls.current?.cancel();
    setSettingsOpen(false);
    setPickingBlackBarPoint(true);
  }

  const settingsAreDefault =
    blackBarClick === DEFAULT_SETTINGS.blackBarClick &&
    blackBarTarget === DEFAULT_SETTINGS.blackBarTarget &&
    savedBlackBarPoints.length === 0 &&
    mouseHover === DEFAULT_SETTINGS.mouseHover &&
    reverseWheel === DEFAULT_SETTINGS.reverseWheel &&
    reverseSwipe === DEFAULT_SETTINGS.reverseSwipe &&
    hideUnavailableButtons === DEFAULT_SETTINGS.hideUnavailableButtons &&
    DISPLAY_SETTINGS.every((key) => displaySettings[key] === DEFAULT_SETTINGS[key]);

  function resetSettings() {
    // Changing where clicks land must not leave a press that began under the old settings.
    controls.current?.cancel();
    setBlackBarClick(DEFAULT_SETTINGS.blackBarClick);
    setBlackBarTarget(DEFAULT_SETTINGS.blackBarTarget);
    setBlackBarPoints(DEFAULT_SETTINGS.blackBarPoints);
    setMouseHover(DEFAULT_SETTINGS.mouseHover);
    setReverseWheel(DEFAULT_SETTINGS.reverseWheel);
    setReverseSwipe(DEFAULT_SETTINGS.reverseSwipe);
    setHideUnavailableButtons(DEFAULT_SETTINGS.hideUnavailableButtons);
    setDisplaySettings({
      autoDisplay: DEFAULT_SETTINGS.autoDisplay,
      threeFingerDisplay: DEFAULT_SETTINGS.threeFingerDisplay,
      middleHoldDisplay: DEFAULT_SETTINGS.middleHoldDisplay,
    });
    setResetSettingsOpen(false);
  }

  return (
    <main>
      <div inert={displayMode !== "normal" ? true : undefined}>
        <header className="remote-header">
          <h1>{t("remote.title")}</h1>
          <div className="remote-header-actions">
            {registration === "ready" && screen === "library" && available && (
              <button
                type="button"
                className="remote-icon-button remote-stream-button"
                onClick={() => {
                  setSettingsOpen(false);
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
            {registration === "ready" && (
              <button
                type="button"
                className="remote-icon-button"
                aria-pressed={settingsOpen}
                onClick={() => setSettingsOpen((open) => !open)}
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
        {gameExitNotice && <p role="status">{gameExitNotice}</p>}
        {displayError && displayMode === "normal" && <p role="alert">{displayError}</p>}
        {registration === "checking" && <p>{t("remote.checking")}</p>}
        {registration === "error" && <button onClick={() => void checkSession()}>{t("remote.retry")}</button>}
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
                autoComplete="off"
              />
            </label>
            <button disabled={busy}>{t("remote.pair")}</button>
          </form>
        )}
        {registration === "ready" && (
          <>
            <section className="remote-settings" hidden={!settingsOpen} aria-labelledby="remote-settings-title">
              <div className="remote-settings-header">
                <button
                  type="button"
                  className="remote-icon-button"
                  onClick={() => setSettingsOpen(false)}
                  aria-label={t("remote.closeSettings")}
                  title={t("remote.closeSettings")}
                >
                  <ArrowLeft aria-hidden="true" />
                </button>
                <h2 id="remote-settings-title">{t("remote.settings")}</h2>
              </div>
              <h3>{t("remote.inputSettings")}</h3>
              <label className="remote-switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={blackBarClick}
                  onChange={(event) => {
                    controls.current?.cancel();
                    setBlackBarClick(event.target.checked);
                  }}
                />
                <span>{t("remote.blackBarClick")}</span>
              </label>
              <div className="remote-black-bar-options">
                <p className="remote-settings-note">{t("remote.blackBarPointHelp")}</p>
                {streamGame && (
                  <p>
                    {savedGamePoint
                      ? t("remote.blackBarPointCurrent", {
                          title: streamGame.title || t("remote.untitledGame"),
                          x: Math.round(savedGamePoint.x * 100),
                          y: Math.round(savedGamePoint.y * 100),
                        })
                      : t("remote.blackBarPointCurrentUnset", {
                          title: streamGame.title || t("remote.untitledGame"),
                        })}
                  </p>
                )}
                <button
                  type="button"
                  className="remote-black-bar-pick"
                  disabled={!blackBarClick || !canPickBlackBarPoint}
                  onClick={startPickingBlackBarPoint}
                >
                  <Crosshair aria-hidden="true" />
                  {t("remote.pickBlackBarPoint")}
                </button>
                {!canPickBlackBarPoint && (
                  <p className="remote-settings-note">{t("remote.pickBlackBarPointUnavailable")}</p>
                )}
                <h4 id="remote-black-bar-target-title">{t("remote.blackBarTarget")}</h4>
                <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-black-bar-target-title">
                  {BLACK_BAR_TARGETS.map((target) => (
                    <label key={target} className="remote-choice" aria-disabled={!blackBarClick || undefined}>
                      <input
                        type="radio"
                        name="remote-black-bar-target"
                        value={target}
                        disabled={!blackBarClick}
                        checked={blackBarTarget === target}
                        onChange={() => {
                          controls.current?.cancel();
                          setBlackBarTarget(target);
                        }}
                      />
                      <span>{t(`remote.blackBarTargets.${target}`)}</span>
                    </label>
                  ))}
                </div>
                <h4 id="remote-black-bar-points-title">{t("remote.blackBarPoints")}</h4>
                {savedBlackBarPoints.length === 0 ? (
                  <p className="remote-settings-note">{t("remote.blackBarPointsEmpty")}</p>
                ) : (
                  <ul className="remote-black-bar-point-list" aria-labelledby="remote-black-bar-points-title">
                    {savedBlackBarPoints.map(([gameId, point]) => {
                      const title = point.title || t("remote.untitledGame");
                      return (
                        <li key={gameId}>
                          <span className="remote-black-bar-point-title">{title}</span>
                          <span>
                            {t("remote.blackBarPointValue", {
                              x: Math.round(point.x * 100),
                              y: Math.round(point.y * 100),
                            })}
                          </span>
                          <button
                            type="button"
                            className="remote-icon-button"
                            aria-label={t("remote.deleteBlackBarPoint", { title })}
                            title={t("remote.deleteBlackBarPoint", { title })}
                            onClick={() => deleteBlackBarPoint(gameId)}
                          >
                            <Trash2 aria-hidden="true" />
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>
              <label className="remote-switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={mouseHover}
                  onChange={(event) => setMouseHover(event.target.checked)}
                />
                <span>{t("remote.mouseHover")}</span>
              </label>
              <label className="remote-switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={reverseWheel}
                  onChange={(event) => setReverseWheel(event.target.checked)}
                />
                <span>{t("remote.reverseWheel")}</span>
              </label>
              <label className="remote-switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={reverseSwipe}
                  onChange={(event) => setReverseSwipe(event.target.checked)}
                />
                <span>{t("remote.reverseSwipe")}</span>
              </label>
              <label className="remote-switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={hideUnavailableButtons}
                  aria-describedby="remote-hide-unavailable-buttons-targets"
                  onChange={(event) => setHideUnavailableButtons(event.target.checked)}
                />
                <span>{t("remote.hideUnavailableButtons")}</span>
              </label>
              <p id="remote-hide-unavailable-buttons-targets" className="remote-settings-note">
                {unavailableFeatures.length > 0
                  ? t("remote.hideUnavailableButtonsTargets", {
                      targets: unavailableFeatures
                        .map((feature) => t(`remote.unavailableFeatures.${feature}`))
                        .join(t("remote.listSeparator")),
                    })
                  : t("remote.hideUnavailableButtonsNoTargets")}
              </p>
              <hr className="remote-settings-divider" />
              <div className="remote-display-settings">
                {DISPLAY_SETTINGS.map((key) => (
                  <div key={key}>
                    <h3 id={`remote-${kebab(key)}-title`}>{t(`remote.${key}`)}</h3>
                    <div
                      className="remote-choice-group"
                      role="radiogroup"
                      aria-labelledby={`remote-${kebab(key)}-title`}
                    >
                      {AUTO_DISPLAYS.map((mode) => {
                        const disabled = mode === "fullscreen" && !canFullscreen;
                        return (
                          <label key={mode} className="remote-choice" aria-disabled={disabled || undefined}>
                            <input
                              type="radio"
                              name={`remote-${kebab(key)}`}
                              value={mode}
                              disabled={disabled}
                              checked={displaySettings[key] === mode}
                              onChange={() => setDisplaySettings((current) => ({ ...current, [key]: mode }))}
                            />
                            <span>{t(`remote.autoDisplayModes.${mode}`)}</span>
                          </label>
                        );
                      })}
                    </div>
                  </div>
                ))}
              </div>
              {!canFullscreen && <p className="remote-settings-note">{t("remote.fullscreenNotSupported")}</p>}
              <button
                type="button"
                className="remote-settings-reset"
                disabled={settingsAreDefault}
                onClick={() => setResetSettingsOpen(true)}
              >
                {t("remote.resetSettings")}
              </button>
              {resetSettingsOpen && (
                <dialog
                  ref={resetSettingsDialog}
                  className="remote-confirm"
                  aria-labelledby="remote-reset-settings-title"
                  aria-describedby="remote-reset-settings-description"
                  onCancel={(event) => {
                    event.preventDefault();
                    setResetSettingsOpen(false);
                  }}
                >
                  <h2 id="remote-reset-settings-title">{t("remote.resetSettingsConfirmation")}</h2>
                  <p id="remote-reset-settings-description">{t("remote.resetSettingsHint")}</p>
                  <div className="controls">
                    <button data-autofocus onClick={() => setResetSettingsOpen(false)}>
                      {t("remote.cancelResetSettings")}
                    </button>
                    <button className="remote-confirm-danger" onClick={resetSettings}>
                      {t("remote.resetSettingsAction")}
                    </button>
                  </div>
                </dialog>
              )}
            </section>
            <div hidden={settingsOpen || screen !== "library"}>
              <RemoteGames
                visible={!settingsOpen && screen === "library"}
                available={available}
                onStreamChanged={streamChanged}
                onStreamReady={streamReady}
                onUnauthorized={unauthorized}
              />
            </div>
            <div hidden={settingsOpen || screen !== "stream"}>
              <div className="remote-stream-bar">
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
                    <button onClick={() => void stopStream()} disabled={stopBusy || gameExitBusy}>
                      <Square aria-hidden="true" />
                      <span>{t("remote.stopStream")}</span>
                    </button>
                    <button disabled={gameExitBusy || stopBusy} onClick={() => void prepareGameExit()}>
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
                      aria-label={t(showStreamStats ? "remote.hideStreamStats" : "remote.showStreamStats")}
                      title={t(showStreamStats ? "remote.hideStreamStats" : "remote.showStreamStats")}
                      aria-pressed={showStreamStats}
                      onClick={() => setShowStreamStats((show) => !show)}
                    >
                      <Activity aria-hidden="true" />
                      <span>{t("remote.streamStatsShort")}</span>
                    </button>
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
                </div>
              </div>
              {/* Shown right below the toolbar so it stays visible in landscape, where the video fills the screen. */}
              {hostVolumeOpen && (
                <HostVolumePanel request={remoteActionRequest} onClose={() => setHostVolumeOpen(false)} />
              )}
              {menuBarOpen && menuBar && inputReady && (
                <section
                  className="remote-text-panel remote-volume-panel"
                  aria-label={t("remote.menuBar.title")}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      event.stopPropagation();
                      setMenuBarOpen(false);
                    }
                  }}
                >
                  <div className="remote-volume-header">
                    <h2>{t("remote.menuBar.title")}</h2>
                    <button
                      type="button"
                      className="remote-icon-button"
                      aria-label={t("remote.menuBar.close")}
                      title={t("remote.menuBar.close")}
                      onClick={() => setMenuBarOpen(false)}
                    >
                      <X aria-hidden="true" />
                    </button>
                  </div>
                  <div className="remote-menu-bar-items">
                    {menuBar.map((item, index) => (
                      <button
                        key={index}
                        type="button"
                        disabled={!item.enabled}
                        onClick={() => {
                          if (sendInput.current({ action: "openmenu", index })) setMenuBarOpen(false);
                        }}
                      >
                        {item.label || t("remote.menuBar.unnamed", { number: index + 1 })}
                      </button>
                    ))}
                  </div>
                </section>
              )}
              {captureNotice && !hostVolumeOpen && (
                <section
                  className="remote-text-panel remote-volume-panel"
                  aria-label={t("remote.hostVolume.captureTitle")}
                >
                  {captureNoticeView(captureNotice)}
                </section>
              )}
              {available && (
                <details className="remote-stream-hints">
                  <summary>{t("remote.controlsHelp")}</summary>
                  {!inputReady && (
                    <p className="remote-stream-hints-note">
                      {t(controlChannel ? "remote.noControlHint" : "remote.inputUnavailable")}
                    </p>
                  )}
                  <h3>{t("remote.controlsGuide.inputTitle")}</h3>
                  <ul>
                    <li>{t("remote.controlsGuide.tap")}</li>
                    <li>{t("remote.controlsGuide.hold")}</li>
                    <li>{t("remote.controlsGuide.swipe")}</li>
                    <li>{t("remote.controlsGuide.twoFingers")}</li>
                  </ul>
                  <h3>{t("remote.controlsGuide.textTitle")}</h3>
                  <ul>
                    <li>{t("remote.controlsGuide.textUsage")}</li>
                    <li>{t("remote.controlsGuide.textPurpose")}</li>
                  </ul>
                  <h3>{t("remote.controlsGuide.displayTitle")}</h3>
                  <ul>
                    {threeFingerDisplay !== "none" && <li>{t("remote.controlsGuide.displayEnter")}</li>}
                    {middleHoldDisplay !== "none" && <li>{t("remote.controlsGuide.displayEnterMiddle")}</li>}
                    <li>{t("remote.controlsGuide.displayExit")}</li>
                    <li>{t("remote.controlsGuide.displayCaution")}</li>
                    {appleMobile && <li>{t("remote.controlsGuide.fullscreenUnsupported")}</li>}
                  </ul>
                </details>
              )}
              {gameExitTarget && (
                <dialog
                  ref={gameExitDialog}
                  className="remote-confirm"
                  aria-labelledby="remote-game-exit-title"
                  onCancel={(event) => {
                    event.preventDefault();
                    setGameExitTarget(null);
                  }}
                >
                  <h2 id="remote-game-exit-title">
                    {t("remote.gameExitConfirmation", { title: gameExitTarget.title || t("remote.untitledGame") })}
                  </h2>
                  <dl>
                    <dt>{t("remote.closeGame")}</dt>
                    <dd>{t("remote.closeGameHint")}</dd>
                    <dt>{t("remote.forceExitGame")}</dt>
                    <dd>{t("remote.forceExitGameHint")}</dd>
                  </dl>
                  <div className="controls">
                    <button data-autofocus onClick={() => setGameExitTarget(null)}>
                      {t("remote.cancelExitGame")}
                    </button>
                    <button onClick={() => void exitGame(false)}>{t("remote.closeGame")}</button>
                    <button className="remote-confirm-danger" onClick={() => void exitGame(true)}>
                      {t("remote.forceExitGame")}
                    </button>
                  </div>
                </dialog>
              )}
            </div>
          </>
        )}
      </div>
      {registration === "ready" && available && (
        <div
          hidden={settingsOpen || screen !== "stream"}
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
          {/* The toolbar is out of view while expanded or fullscreen, so repeat the notice over the video. */}
          {(displayMode !== "normal" || keyboardFrame) && captureNotice && (
            <div className="remote-display-error remote-capture-overlay">{captureNoticeView(captureNotice)}</div>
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
              <div className="remote-stream-stats">
                {!videoInfo ? (
                  t("remote.videoInfoWaiting")
                ) : (
                  <>
                    <div>
                      {t("remote.videoResolution")}:{" "}
                      {videoInfo.width && videoInfo.height
                        ? `${videoInfo.width} × ${videoInfo.height}`
                        : t("remote.videoInfoWaiting")}
                    </div>
                    <div>
                      {t("remote.videoFps")}:{" "}
                      {!videoInfo.fpsAvailable
                        ? t("remote.videoFpsUnavailable")
                        : videoInfo.fps === null
                          ? t("remote.videoInfoWaiting")
                          : `${videoInfo.fps.toFixed(1)} fps`}
                    </div>
                    {statsError ? (
                      <div role="alert">{t("remote.streamStatsError")}</div>
                    ) : (
                      <>
                        <div>
                          {t("remote.videoBitrate")}:{" "}
                          {bitrates?.video == null
                            ? t("remote.videoInfoWaiting")
                            : `${(bitrates.video / 1_000_000).toFixed(2)} Mbps`}
                        </div>
                        <div>
                          {t("remote.audioBitrate")}:{" "}
                          {bitrates?.audio == null
                            ? t("remote.videoInfoWaiting")
                            : `${(bitrates.audio / 1000).toFixed(1)} kbps`}
                        </div>
                        <div>
                          {t("remote.remoteAddress")}:{" "}
                          {remoteAddress === undefined
                            ? t("remote.videoInfoWaiting")
                            : (remoteAddress ?? t("remote.remoteAddressUnavailable"))}
                        </div>
                      </>
                    )}
                  </>
                )}
              </div>
            )}
          </div>
          {textInputOpen && (
            <form
              className="remote-text-panel"
              aria-label={t("remote.textInputTitle")}
              onSubmit={submitTextInput}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.stopPropagation();
                  setTextInputOpen(false);
                }
              }}
            >
              <div className="remote-edit-keys" role="group" aria-label={t("remote.editKeys")}>
                {editKeys.map(({ key, Icon }) => (
                  <button
                    key={key}
                    type="button"
                    aria-label={t(`remote.editKeyNames.${key}`)}
                    title={t(`remote.editKeyNames.${key}`)}
                    onPointerDown={keepTextFocus}
                    onMouseDown={keepTextFocus}
                    onClick={() => sendInput.current({ action: "key", key })}
                  >
                    {Icon ? <Icon aria-hidden="true" /> : <span aria-hidden="true">Del</span>}
                  </button>
                ))}
              </div>
              <div className="remote-text-row">
                <input
                  ref={textInputField}
                  type="text"
                  value={textInput}
                  maxLength={200}
                  enterKeyHint="send"
                  aria-label={t("remote.textInputTitle")}
                  autoComplete="off"
                  onChange={(event) => setTextInput(event.target.value)}
                />
                <button
                  type="submit"
                  className="remote-confirm-primary"
                  disabled={!textInput.replace(/\p{Cc}/gu, "")}
                  onPointerDown={keepTextFocus}
                  onMouseDown={keepTextFocus}
                >
                  {t("remote.sendText")}
                </button>
                <button
                  type="button"
                  className="remote-icon-button"
                  aria-label={t("remote.closeTextInput")}
                  title={t("remote.closeTextInput")}
                  onClick={() => setTextInputOpen(false)}
                >
                  <X aria-hidden="true" />
                </button>
              </div>
            </form>
          )}
          {audioPrompt && (
            <dialog
              ref={audioDialog}
              className="remote-confirm"
              aria-labelledby="remote-audio-prompt-title"
              aria-describedby="remote-audio-prompt-description"
              onCancel={(event) => {
                event.preventDefault();
                mutedByUser.current = true;
                setAudioPrompt(false);
              }}
            >
              <h2 id="remote-audio-prompt-title">{t("remote.audioPrompt")}</h2>
              <p id="remote-audio-prompt-description">{t("remote.audioPromptHint")}</p>
              <div className="controls">
                <button
                  onClick={() => {
                    mutedByUser.current = true;
                    setAudioPrompt(false);
                  }}
                >
                  {t("remote.continueMuted")}
                </button>
                <button
                  data-autofocus
                  className="remote-confirm-primary"
                  onClick={() => {
                    setAudioPrompt(false);
                    play(true);
                  }}
                >
                  {t("remote.enableAudio")}
                </button>
              </div>
            </dialog>
          )}
        </div>
      )}
    </main>
  );
}
