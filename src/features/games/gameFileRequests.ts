/** Files chosen or dropped to register as a game, handed to the registration dialog. */
export const gameFileRequests = new EventTarget();

export class GameFileRequest extends Event {
  constructor(
    readonly paths: readonly string[],
    readonly install: boolean,
  ) {
    super("request");
  }
}

/** `install` is for a file chosen to be run as an installer in Sandboxie. */
export function requestGameFileRegistration(paths: readonly string[], install = false) {
  gameFileRequests.dispatchEvent(new GameFileRequest(paths, install));
}

/** Takes the files dropped on the window in place of registering them as a game. */
type FileDropTaker = { onDragging: (dragging: boolean) => void; onDrop: (paths: readonly string[]) => void };
let taker: FileDropTaker | null = null;

export function fileDropTaker() {
  return taker;
}

/** Has dropped files go to `next`, as while a dialog for them is open, until the result is called. */
export function takeFileDrops(next: FileDropTaker) {
  taker = next;
  return () => {
    if (taker === next) taker = null;
  };
}

export type GameFile = {
  executablePath: string;
  title: string;
  shortcutArguments: boolean;
  /** Whether it is a folder, which can only be copied into a box. */
  copied?: boolean;
  /** The name of an installer directly in the folder, which may have to be run instead. */
  installer?: string | null;
};

const inspectErrors = [
  "unsupported_file",
  "file_not_found",
  "invalid_path",
  "shortcut_unreadable",
  "shortcut_target_unsupported",
  "shortcut_target_not_found",
  "sandboxie_shortcut",
] as const;

/** The translation key under `home.gameFile.errors` for a command's error. */
export function gameFileErrorKey(error: unknown) {
  if (typeof error === "string") {
    if ((inspectErrors as readonly string[]).includes(error)) return error;
    if (error === "duplicate" || error === "invalid_title") return error;
  }
  return "default";
}
