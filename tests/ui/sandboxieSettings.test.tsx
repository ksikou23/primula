// @vitest-environment jsdom
import { act, Profiler } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { GameSandboxieSettings } from "../../src/features/games/GameSandboxieSettings";
import { SandboxieSettings } from "../../src/features/settings/launch/SandboxieSettings";
import {
  dismissSettingsNotice,
  getSettingsNotices,
  initializeSettings,
  refreshSandboxieSettings,
} from "../../src/settings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
  for (const notice of getSettingsNotices()) dismissSettingsNotice(notice.id);
});

async function setup(
  globalEnabled: boolean,
  gameEnabled: boolean,
  boxName: string | null = "DetectedBox",
  sandboxieFailures = 0,
  installDir: string | null = null,
) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_ui_settings") return {};
    if (command === "get_tray_enabled") return true;
    if (command === "get_windows_startup_status") return { available: true, enabled: false };
    if (command === "get_playtime_settings") return {};
    if (command === "get_background_mute_settings") return {};
    if (command === "get_sandboxie_settings") {
      if (sandboxieFailures > 0) {
        sandboxieFailures -= 1;
        throw new Error("failed to load");
      }
      return { enabled: globalEnabled, installDir, defaultBox: "DefaultBox", keepVolume: true };
    }
    if (command === "get_game_sandboxie_settings")
      return { enabled: gameEnabled, boxName, virtualExecutablePath: "C:\\sandbox\\game.exe" };
    if (command === "list_sandboxie_boxes") return ["DefaultBox", "DetectedBox", "BoxA", "OtherBox"];
    if (command === "rename_box") return;
    if (command === "set_game_sandboxie_settings" || command === "set_sandboxie_settings") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  await initializeSettings();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  return {
    root,
    cleanup: async () => {
      await act(async () => root.unmount());
      container.remove();
    },
  };
}

function button(text: string): HTMLButtonElement {
  return Array.from(document.querySelectorAll("button")).find((item) => item.textContent === text)!;
}

function input(label: string): HTMLInputElement {
  const element = Array.from(document.querySelectorAll("label")).find((item) => item.textContent?.includes(label))!;
  return document.getElementById(element.htmlFor) as HTMLInputElement;
}

async function edit(element: HTMLInputElement, value: string) {
  await act(async () => {
    element.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(element, value);
    element.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function choose(element: HTMLElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(element, value);
    element.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

it("displays loaded Sandboxie settings on the first render", async () => {
  const { root, cleanup } = await setup(true, false, "DetectedBox", 0, "C:\\Sandboxie");
  const initialValues: Array<{ enabled: string | null; installDir: string; defaultBox: string }> = [];
  try {
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "get_sandboxie_settings")).toHaveLength(1);
    await act(async () =>
      root.render(
        <Profiler
          id="settings"
          onRender={(_, phase) => {
            if (phase === "mount")
              initialValues.push({
                enabled: document.querySelector<HTMLElement>('[role="switch"]')!.getAttribute("aria-checked"),
                installDir: input("settings.launch.sandboxie.installDir").value,
                defaultBox: input("settings.launch.sandboxie.defaultBox").value,
              });
          }}
        >
          <SandboxieSettings />
        </Profiler>,
      ),
    );
    expect(initialValues).toEqual([{ enabled: "true", installDir: "C:\\Sandboxie", defaultBox: "DefaultBox" }]);
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "get_sandboxie_settings")).toHaveLength(1);
  } finally {
    await cleanup();
  }
});

it("allows retrying Sandboxie settings after an initial load failure", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { root, cleanup } = await setup(true, false, "DetectedBox", 2);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    expect(document.body.textContent).toContain("settings.launch.sandboxie.loadError");
    expect(document.querySelector<HTMLElement>('[role="switch"]')!.getAttribute("aria-disabled")).toBe("true");
    await act(async () => button("audio.retry").click());
    expect(document.body.textContent).not.toContain("settings.launch.sandboxie.loadError");
    expect(document.querySelector<HTMLElement>('[role="switch"]')!.getAttribute("aria-checked")).toBe("true");
    expect(input("settings.launch.sandboxie.defaultBox").value).toBe("DefaultBox");
  } finally {
    await cleanup();
  }
});

it("saves the global switch immediately and rolls back a failed save", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const toggle = document.querySelector<HTMLElement>('[role="switch"]')!;
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw new Error("failed");
    });
    await act(async () => toggle.click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("set_sandboxie_settings", {
      settings: { enabled: true, installDir: null, defaultBox: "DefaultBox", keepVolume: true },
    });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(getSettingsNotices().map((notice) => notice.message)).toContain("settings.launch.sandboxie.saveError");
    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(document.body.textContent).not.toContain("common.save");
  } finally {
    await cleanup();
  }
});

it("saves the volume memory switch", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const toggle = document.querySelectorAll<HTMLElement>('[role="switch"]')[1];
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    await act(async () => toggle.click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("set_sandboxie_settings", {
      settings: { enabled: false, installDir: null, defaultBox: "DefaultBox", keepVolume: false },
    });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
  } finally {
    await cleanup();
  }
});

it("saves the switch that takes snapshots of every new game, off by default", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const toggle = document.querySelectorAll<HTMLElement>('[role="switch"]')[2];
    expect(document.body.textContent).toContain("settings.launch.sandboxie.snapshotNewGames");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    await act(async () => toggle.click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("set_sandboxie_settings", {
      settings: {
        enabled: false,
        installDir: null,
        defaultBox: "DefaultBox",
        keepVolume: true,
        snapshotNewGames: true,
      },
    });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
  } finally {
    await cleanup();
  }
});

it("saves global text on blur and retains concurrent switch changes", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const box = input("settings.launch.sandboxie.defaultBox");
    await edit(box, "  Games  ");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_sandboxie_settings", expect.anything());
    await act(async () => {
      box.blur();
      document.querySelector<HTMLElement>('[role="switch"]')!.click();
    });
    const saves = mocks.invoke.mock.calls.filter(([command]) => command === "set_sandboxie_settings");
    expect(saves.map(([, args]) => args.settings)).toEqual([
      { enabled: false, installDir: null, defaultBox: "Games", keepVolume: true },
      { enabled: true, installDir: null, defaultBox: "Games", keepVolume: true },
    ]);
    expect(box.value).toBe("Games");
  } finally {
    await cleanup();
  }
});

it("queues a switch change behind an unfinished global text save", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const box = input("settings.launch.sandboxie.defaultBox");
    await edit(box, "Games");
    let finish!: () => void;
    mocks.invoke.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    await act(async () => box.blur());
    await act(async () => document.querySelector<HTMLElement>('[role="switch"]')!.click());
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "set_sandboxie_settings")).toHaveLength(1);
    await act(async () => finish());
    const saves = mocks.invoke.mock.calls.filter(([command]) => command === "set_sandboxie_settings");
    expect(saves.map(([, args]) => args.settings)).toEqual([
      { enabled: false, installDir: null, defaultBox: "Games", keepVolume: true },
      { enabled: true, installDir: null, defaultBox: "Games", keepVolume: true },
    ]);
  } finally {
    await cleanup();
  }
});

it("does not enable global integration after an earlier field save fails", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const box = input("settings.launch.sandboxie.defaultBox");
    await edit(box, "Games");
    let fail!: (reason: Error) => void;
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(
      () =>
        new Promise<void>((_, reject) => {
          fail = reject;
        }),
    );
    await act(async () => box.blur());
    const toggle = document.querySelector<HTMLElement>('[role="switch"]')!;
    await act(async () => toggle.click());
    await act(async () => fail(new Error("failed")));
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "set_sandboxie_settings")).toHaveLength(1);
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(document.body.textContent).toContain("settings.launch.sandboxie.saveError");
  } finally {
    await cleanup();
  }
});

it("does not enable global integration with an empty default box", async () => {
  const { root, cleanup } = await setup(false, false);
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const box = input("settings.launch.sandboxie.defaultBox");
    await edit(box, "");
    await act(async () => {
      box.blur();
      document.querySelector<HTMLElement>('[role="switch"]')!.click();
    });
    expect(document.body.textContent).toContain("settings.launch.sandboxie.invalidBox");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_sandboxie_settings", expect.anything());
  } finally {
    await cleanup();
  }
});

it("requires confirmation before switching to normal launch and preserves the configuration", async () => {
  const { root, cleanup } = await setup(true, true);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    await act(async () => document.querySelector<HTMLElement>('[role="switch"]')!.click());
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_game_sandboxie_settings", expect.anything());
    expect(document.body.textContent).toContain("games.sandboxie.confirmDescription");
    await act(async () => button("games.sandboxie.confirm").click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_sandboxie_settings", {
      gameId: "game",
      enabled: false,
      boxName: "DetectedBox",
      virtualExecutablePath: "C:\\sandbox\\game.exe",
      expectedEnabled: true,
    });
    expect(document.querySelector<HTMLElement>('[role="switch"]')!.getAttribute("aria-checked")).toBe("false");
  } finally {
    await cleanup();
  }
});

it("keeps Sandboxie enabled when the normal-launch confirmation is cancelled", async () => {
  const { root, cleanup } = await setup(true, true);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const toggle = document.querySelector<HTMLElement>('[role="switch"]')!;
    await act(async () => toggle.click());
    await act(async () => button("common.cancel").click());
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_game_sandboxie_settings", expect.anything());
  } finally {
    await cleanup();
  }
});

it("saves game settings while disabled and then enables them without losing changes", async () => {
  const { root, cleanup } = await setup(true, false, null);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    await act(async () => path.blur());
    await act(async () => input("games.sandboxie.inherit").click());
    expect(document.body.textContent).toContain("games.sandboxie.invalidBox");
    const box = input("games.sandboxie.box");
    const boxError = document.getElementById(box.getAttribute("aria-describedby")!);
    expect(boxError?.textContent).toBe("games.sandboxie.invalidBox");
    expect(boxError?.parentElement).toBe(box.parentElement?.parentElement);
    await choose(box, "BoxA");
    await act(async () => {
      document.querySelector<HTMLElement>('[role="switch"]')!.click();
    });
    const saves = mocks.invoke.mock.calls.filter(([command]) => command === "set_game_sandboxie_settings");
    expect(saves.map(([, args]) => args)).toEqual([
      {
        gameId: "game",
        enabled: false,
        boxName: null,
        virtualExecutablePath: "C:\\Games\\new.exe",
        expectedEnabled: false,
      },
      {
        gameId: "game",
        enabled: false,
        boxName: "BoxA",
        virtualExecutablePath: "C:\\Games\\new.exe",
        expectedEnabled: false,
      },
      {
        gameId: "game",
        enabled: true,
        boxName: "BoxA",
        virtualExecutablePath: "C:\\Games\\new.exe",
        expectedEnabled: false,
      },
    ]);
  } finally {
    await cleanup();
  }
});

it("renames the game's box, and offers the boxes there are for one that is gone", async () => {
  const opened = await setup(true, true);
  try {
    await act(async () => opened.root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const rename = document.querySelector<HTMLElement>('[aria-label="games.boxSnapshots.renameBox"]')!;
    await act(async () => rename.click());
    await edit(input("games.boxSnapshots.boxName"), "detectedbox");
    await act(async () => button("games.boxSnapshots.renameSave").click());
    expect(mocks.invoke).toHaveBeenCalledWith("rename_box", {
      boxName: "DetectedBox",
      boxId: null,
      newName: "detectedbox",
    });
    // Closing does not save the old name again.
    await act(async () => button("common.close").click());
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_game_sandboxie_settings", expect.anything());
  } finally {
    await opened.cleanup();
  }

  const { root, cleanup } = await setup(true, true, "GoneBox");
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    expect(document.body.textContent).toContain("games.sandboxie.boxMissing");
    expect(document.querySelector('[aria-label="games.boxSnapshots.renameBox"]')).toBeNull();
    await choose(input("games.sandboxie.box"), "BoxA");
    expect(document.body.textContent).not.toContain("games.sandboxie.boxMissing");
    expect(mocks.invoke).toHaveBeenCalledWith(
      "set_game_sandboxie_settings",
      expect.objectContaining({ boxName: "BoxA", enabled: true }),
    );
  } finally {
    await cleanup();
  }
});

it("saves default box inheritance immediately", async () => {
  const { root, cleanup } = await setup(false, true);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const box = input("games.sandboxie.box");
    expect(box.disabled).toBe(false);
    expect(document.body.textContent).not.toContain("games.sandboxie.boxInherited");
    expect(button("games.sandboxie.show").disabled).toBe(true);
    await act(async () => input("games.sandboxie.inherit").click());
    expect(box.disabled).toBe(true);
    const description = document.getElementById(box.getAttribute("aria-describedby")!);
    expect(description?.textContent).toBe("games.sandboxie.boxInherited");
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_sandboxie_settings", {
      gameId: "game",
      enabled: true,
      boxName: null,
      virtualExecutablePath: "C:\\sandbox\\game.exe",
      expectedEnabled: true,
    });
    await act(async () => input("games.sandboxie.inherit").click());
    expect(box.disabled).toBe(false);
    expect(document.body.textContent).not.toContain("games.sandboxie.boxInherited");
  } finally {
    await cleanup();
  }
});

it("blocks an invalid path and reports a failed automatic save", async () => {
  const { root, cleanup } = await setup(true, false);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const path = input("games.sandboxie.path");
    await edit(path, "");
    await act(async () => path.blur());
    await act(async () => document.querySelector<HTMLElement>('[role="switch"]')!.click());
    expect(document.body.textContent).toContain("games.sandboxie.invalidPath");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_game_sandboxie_settings", expect.anything());
    await edit(path, "C:\\Games\\new.exe");
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw new Error("failed");
    });
    await act(async () => path.blur());
    expect(document.body.textContent).toContain("games.sandboxie.saveError");
    expect(getSettingsNotices().map((notice) => notice.message)).toContain("games.sandboxie.saveError");
  } finally {
    await cleanup();
  }
});

it("waits for the pending field save before closing the game settings", async () => {
  const { root, cleanup } = await setup(true, true);
  const onClose = vi.fn();
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={onClose} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    let finish!: () => void;
    mocks.invoke.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    await act(async () => {
      path.blur();
      button("common.close").click();
    });
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => finish());
    expect(onClose).toHaveBeenCalledOnce();
    expect(mocks.invoke).toHaveBeenCalledWith("set_game_sandboxie_settings", {
      gameId: "game",
      enabled: true,
      boxName: "DetectedBox",
      virtualExecutablePath: "C:\\Games\\new.exe",
      expectedEnabled: true,
    });
  } finally {
    await cleanup();
  }
});

it("retries a failed field save when closing the game settings", async () => {
  const { root, cleanup } = await setup(true, true);
  const onClose = vi.fn();
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={onClose} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw new Error("failed");
    });
    await act(async () => path.blur());
    expect(document.body.textContent).toContain("games.sandboxie.saveError");
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => button("common.close").click());
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "set_game_sandboxie_settings")).toHaveLength(2);
    expect(mocks.invoke).toHaveBeenLastCalledWith("set_game_sandboxie_settings", {
      gameId: "game",
      enabled: true,
      boxName: "DetectedBox",
      virtualExecutablePath: "C:\\Games\\new.exe",
      expectedEnabled: true,
    });
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await cleanup();
  }
});

it("allows discarding an unsaved field after a save failure", async () => {
  const { root, cleanup } = await setup(true, true);
  const onClose = vi.fn();
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={onClose} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw new Error("failed");
    });
    await act(async () => path.blur());
    await edit(path, "");
    expect(document.body.textContent).toContain("games.sandboxie.saveError");
    await act(async () => button("games.sandboxie.discardAndClose").click());
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "set_game_sandboxie_settings")).toHaveLength(1);
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await cleanup();
  }
});

it("keeps the failed-save option after another field is saved", async () => {
  const { root, cleanup } = await setup(true, true);
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={() => {}} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw new Error("failed");
    });
    await act(async () => path.blur());
    const box = input("games.sandboxie.box");
    await choose(box, "OtherBox");
    expect(document.body.textContent).toContain("games.sandboxie.saveError");
    expect(button("games.sandboxie.discardAndClose")).toBeTruthy();
  } finally {
    await cleanup();
  }
});

it("prevents stale edits from changing a launcher enabled elsewhere", async () => {
  const { root, cleanup } = await setup(true, false);
  const onClose = vi.fn();
  try {
    await act(async () => root.render(<GameSandboxieSettings gameId="game" onClose={onClose} />));
    const path = input("games.sandboxie.path");
    await edit(path, "C:\\Games\\new.exe");
    vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.invoke.mockImplementationOnce(async () => {
      throw "sandboxie_settings_changed";
    });
    await act(async () => path.blur());
    expect(document.body.textContent).toContain("games.sandboxie.changedError");
    expect(path.disabled).toBe(true);
    await act(async () => button("common.close").click());
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await cleanup();
  }
});

it("moves the snapshots to a new folder, or only uses it, and asks before clearing it", async () => {
  const { root, cleanup } = await setup(true, false);
  let folder: string | null = "C:\\Snapshots";
  const base = mocks.invoke.getMockImplementation()!;
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "get_sandboxie_settings")
      return { enabled: true, installDir: null, defaultBox: "DefaultBox", keepVolume: true, archiveFolder: folder };
    if (command === "move_snapshot_folder") {
      folder = args!.folder as string;
      return { oldKept: true };
    }
    if (command === "set_sandboxie_settings") {
      folder = (args!.settings as { archiveFolder: string | null }).archiveFolder;
      return;
    }
    return base(command, args);
  });
  await refreshSandboxieSettings();
  const folderInput = () => input("settings.launch.sandboxie.archiveFolder");
  async function change(value: string) {
    await edit(folderInput(), value);
    await act(async () => folderInput().blur());
  }
  try {
    await act(async () => root.render(<SandboxieSettings />));
    expect(folderInput().value).toBe("C:\\Snapshots");

    await change("\\\\NAS\\Primula");
    expect(document.body.textContent).toContain("settings.launch.sandboxie.folderChangeTitle");
    expect(mocks.invoke).not.toHaveBeenCalledWith("set_sandboxie_settings", expect.anything());
    await act(async () => button("settings.launch.sandboxie.moveSnapshots").click());
    expect(mocks.invoke).toHaveBeenCalledWith("move_snapshot_folder", { folder: "\\\\NAS\\Primula" });
    expect(document.body.textContent).toContain("settings.launch.sandboxie.movedKept");
    expect(folderInput().value).toBe("\\\\NAS\\Primula");

    await change("C:\\Other");
    await act(async () => button("settings.launch.sandboxie.keepSnapshots").click());
    expect(folder).toBe("C:\\Other");
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "move_snapshot_folder")).toHaveLength(1);

    await change("");
    expect(document.body.textContent).toContain("settings.launch.sandboxie.folderClearTitle");
    await act(async () => button("common.cancel").click());
    expect(folderInput().value).toBe("C:\\Other");
    expect(folder).toBe("C:\\Other");
    await change(" ");
    await act(async () => button("settings.launch.sandboxie.clearFolder").click());
    expect(folder).toBeNull();
    expect(folderInput().value).toBe("");
  } finally {
    await cleanup();
  }
});

it("keeps the snapshot folder when moving to a new one fails", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { root, cleanup } = await setup(true, false);
  const base = mocks.invoke.getMockImplementation()!;
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "get_sandboxie_settings")
      return {
        enabled: true,
        installDir: null,
        defaultBox: "DefaultBox",
        keepVolume: true,
        archiveFolder: "C:\\Snapshots",
      };
    if (command === "move_snapshot_folder") throw "archive_unavailable";
    return base(command, args);
  });
  await refreshSandboxieSettings();
  try {
    await act(async () => root.render(<SandboxieSettings />));
    const folderInput = input("settings.launch.sandboxie.archiveFolder");
    await edit(folderInput, "\\\\NAS\\Primula");
    await act(async () => folderInput.blur());
    await act(async () => button("settings.launch.sandboxie.moveSnapshots").click());
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      "settings.launch.sandboxie.moveError games.boxSnapshots.errors.archive_unavailable",
    );
    expect(folderInput.value).toBe("C:\\Snapshots");
  } finally {
    await cleanup();
  }
});
