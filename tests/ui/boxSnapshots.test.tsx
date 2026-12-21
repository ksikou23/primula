// @vitest-environment jsdom
import { act, useState, type ComponentProps, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { ArchivedGameRetrieval } from "../../src/features/games/ArchivedGameRetrieval";
import { ArchiveFeature, type ArchiveGroup } from "../../src/features/archive/ArchiveFeature";
import { BoxVersions } from "../../src/features/games/BoxVersions";
import { BoxOperationNotice } from "../../src/features/games/BoxOperationNotice";
import { dismissBoxOperation } from "../../src/features/games/boxOperation";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  reloadGameData: vi.fn(async () => {}),
  openUrl: vi.fn(async () => {}),
  sandboxie: { enabled: true, archiveFolder: "C:\\Snapshots" as string | null },
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("../../src/settings", () => ({ useSettingsSnapshot: () => ({ sandboxie: mocks.sandboxie }) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: (event: { payload: unknown }) => void) => {
    mocks.listeners.set(event, handler);
    return () => {
      mocks.listeners.delete(event);
    };
  },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key),
    i18n: { language: "en" },
  }),
}));
vi.mock("../../src/gameData", () => ({
  useGameData: () => ({
    data: {
      gamesById: new Map([
        ["game-1", { gameId: "game-1", title: "Game A" }],
        ["game-2", { gameId: "game-2", title: "Game B", archived: true }],
      ]),
    },
  }),
  reloadGameData: mocks.reloadGameData,
}));
vi.mock("../../src/features/games/GameThumbnail", () => ({
  GameThumbnail: ({ gameId }: { gameId: string }) => <div>cover {gameId}</div>,
}));

const snapshot = { id: "snapshot-1", label: "Installed", createdAt: "2026-01-02T03:04:05Z", size: 3 * 1024 ** 3 };
const archived = {
  ...snapshot,
  id: "archived-1",
  label: "When archived",
  boxName: "BoxA",
  games: [{ gameId: "game-1", title: "Game A" }],
};

afterEach(() => {
  dismissBoxOperation();
  mocks.invoke.mockReset();
  mocks.reloadGameData.mockClear();
  mocks.sandboxie = { enabled: true, archiveFolder: "C:\\Snapshots" };
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

async function render(element: ReactNode) {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => root.render(element));
  return async () => {
    await act(async () => root.unmount());
  };
}

function buttons(text: string): HTMLButtonElement[] {
  return Array.from(document.querySelectorAll("button")).filter(
    (item) => item.textContent === text || item.getAttribute("aria-label") === text,
  );
}

function button(text: string): HTMLButtonElement {
  return buttons(text)[0];
}

/** The button of the confirmation, which opens after the button that asked for it. */
function confirmButton(text: string): HTMLButtonElement {
  const found = buttons(text);
  return found[found.length - 1];
}

async function click(element: HTMLElement) {
  await act(async () => element.click());
}

async function type(value: string) {
  const input = document.querySelector("input")!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const local = snapshot;

function versions(snapshots: object[] = [local], changes: object = {}) {
  return {
    boxName: "BoxA",
    gameIds: ["game-1"],
    present: true,
    current: null,
    changed: null,
    snapshots,
    ...changes,
  };
}

const renamed = vi.fn();

function boxVersions() {
  return render(<BoxVersions gameId="game-1" boxName="BoxA" boxId={null} onRenamed={renamed} />);
}

function alert() {
  return document.querySelector('[role="alert"]')?.textContent;
}

it("lists the box's versions and names the other games that use the box", async () => {
  mocks.invoke.mockResolvedValue(versions([local], { gameIds: ["game-1", "game-2"] }));
  const cleanup = await boxVersions();
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_box_versions", { boxName: "BoxA", boxId: null });
    const text = document.body.textContent!;
    expect(text).toContain("Installed");
    expect(text).toContain("3 GB");
    expect(text).toContain('games.boxSnapshots.sharedBox {"games":"Game B"}');
    expect(button("games.boxSnapshots.delete")).toBeDefined();
    expect(button("games.boxSnapshots.archive")).toBeDefined();
  } finally {
    await cleanup();
  }
});

it("draws the versions as a tree and marks the one the box is at", async () => {
  const branch = { ...local, id: "snapshot-2", label: "Route B", parent: "snapshot-1", computer: "PC-B" };
  mocks.invoke.mockResolvedValue(versions([branch, local], { current: "snapshot-2" }));
  const cleanup = await boxVersions();
  try {
    const current = document.querySelector("li[data-current]");
    expect(current?.textContent).toContain("Route B");
    expect(current?.textContent).toContain("games.boxSnapshots.current");
    expect(current?.textContent).toContain("PC-B");
    expect(document.querySelectorAll("li[data-current]")).toHaveLength(1);
    // The line from the newer version reaches the older one.
    expect(document.querySelectorAll("li svg line")).toHaveLength(2);
  } finally {
    await cleanup();
  }
});

it("tells what a version added after its parent, and the whole size of one without", async () => {
  const later = { ...local, id: "snapshot-2", label: "Played", parent: "snapshot-1", addedSize: 5 * 1024 ** 2 };
  mocks.invoke.mockResolvedValue(versions([later, { ...local, addedSize: null }]));
  const cleanup = await boxVersions();
  try {
    const [laterRow, firstRow] = Array.from(document.querySelectorAll("li"));
    expect(laterRow.textContent).toContain('games.boxSnapshots.addedSize {"added":"5 MB","total":"3 GB"}');
    expect(firstRow.textContent).toContain("3 GB");
    expect(firstRow.textContent).not.toContain("games.boxSnapshots.addedSize");
  } finally {
    await cleanup();
  }
});

it("names versions saved by themselves and shows them once saved", async () => {
  const first = { ...local, id: "first", automatic: true, label: "Auto-save" };
  const later = { ...local, id: "later", parent: "first", automatic: true, label: "Auto-save" };
  mocks.invoke.mockResolvedValueOnce(versions([first]));
  const cleanup = await boxVersions();
  try {
    expect(document.body.textContent).toContain("games.boxSnapshots.firstVersion");
    expect(document.body.textContent).not.toContain("games.boxSnapshots.automatic");
    mocks.invoke.mockResolvedValueOnce(versions([later, first]));
    await act(async () => mocks.listeners.get("box-versions-changed")?.({ payload: "BoxB" }));
    expect(document.body.textContent).not.toContain("games.boxSnapshots.automatic");
    await act(async () => mocks.listeners.get("box-versions-changed")?.({ payload: "boxa" }));
    expect(document.body.textContent).toContain("games.boxSnapshots.automatic");
  } finally {
    await cleanup();
  }
});

it("renames a version", async () => {
  const automatic = { ...local, automatic: true, label: "Auto-save", parent: null };
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions([automatic]);
    if (command === "rename_box_snapshot") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    await click(document.querySelector<HTMLButtonElement>('button[aria-label="games.boxSnapshots.rename"]')!);
    expect(document.body.textContent).toContain("games.boxSnapshots.renameAutomatic");
    const input = Array.from(document.querySelectorAll("input")).pop()!;
    expect(input.value).toBe("");
    expect(button("games.boxSnapshots.renameSave").disabled).toBe(true);
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "  Route A  ");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(button("games.boxSnapshots.renameSave"));
    expect(mocks.invoke).toHaveBeenCalledWith("rename_box_snapshot", { snapshotId: "snapshot-1", label: "Route A" });
    expect(document.body.textContent).toContain("games.boxSnapshots.renamed");
  } finally {
    await cleanup();
  }
});

it("locks a version so that it cannot be deleted, and unlocks it", async () => {
  let locked = false;
  mocks.invoke.mockImplementation(async (command: string, args?: { locked?: boolean }) => {
    if (command === "list_box_versions") return versions([{ ...local, locked }]);
    if (command === "set_box_snapshot_locked") {
      locked = args!.locked!;
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    expect(button("games.boxSnapshots.delete").disabled).toBe(false);
    await click(document.querySelector<HTMLButtonElement>('button[aria-label="games.boxSnapshots.lock"]')!);
    expect(mocks.invoke).toHaveBeenCalledWith("set_box_snapshot_locked", { snapshotId: "snapshot-1", locked: true });
    expect(document.body.textContent).toContain("games.boxSnapshots.locked");
    expect(document.querySelector('[aria-label="games.boxSnapshots.lockedMark"]')).not.toBeNull();
    expect(button("games.boxSnapshots.delete").disabled).toBe(true);
    expect(button("games.boxSnapshots.delete").parentElement!.title).toBe("games.boxSnapshots.deleteLocked");

    await click(document.querySelector<HTMLButtonElement>('button[aria-label="games.boxSnapshots.unlock"]')!);
    expect(mocks.invoke).toHaveBeenCalledWith("set_box_snapshot_locked", { snapshotId: "snapshot-1", locked: false });
    expect(document.querySelector('[aria-label="games.boxSnapshots.lockedMark"]')).toBeNull();
    expect(button("games.boxSnapshots.delete").disabled).toBe(false);
  } finally {
    await cleanup();
  }
});

it("saves a version with the entered name and shows its progress", async () => {
  let finish: () => void = () => {};
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions([]);
    if (command === "create_box_snapshot") {
      await new Promise<void>((resolve) => (finish = resolve));
      return snapshot;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    expect(document.body.textContent).toContain("games.boxSnapshots.empty");
    await click(button("games.boxSnapshots.create"));
    expect(alert()).toBe("games.boxSnapshots.errors.invalid_label");
    expect(mocks.invoke).not.toHaveBeenCalledWith("create_box_snapshot", expect.anything());

    await type("  Installed  ");
    await click(button("games.boxSnapshots.create"));
    expect(mocks.invoke).toHaveBeenCalledWith("create_box_snapshot", { gameId: "game-1", label: "Installed" });
    expect(button("games.boxSnapshots.create").disabled).toBe(true);
    await act(async () =>
      mocks.listeners.get("box-snapshot-progress")?.({
        payload: { boxName: "BoxA", done: 512 * 1024 ** 2, total: 1024 ** 3 },
      }),
    );
    expect(document.querySelector('[role="status"]')?.textContent).toContain('"percent":50');

    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "list_box_versions") return versions();
      throw new Error(`Unexpected command: ${command}`);
    });
    await act(async () => finish());
    expect(document.body.textContent).toContain("games.boxSnapshots.created");
    expect(document.body.textContent).toContain("Installed");
    expect(document.querySelector("input")!.value).toBe("");
  } finally {
    await cleanup();
  }
});

it("restores a version, even one saved on another PC, after confirmation", async () => {
  const elsewhere = { ...local, id: "snapshot-2", label: "Elsewhere", computer: "PC-B" };
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions([elsewhere, local]);
    if (command === "restore_box_snapshot") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    expect(buttons("games.boxSnapshots.restore")).toHaveLength(2);
    expect(buttons("games.boxSnapshots.delete")).toHaveLength(2);
    await click(button("games.boxSnapshots.restore"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());
    expect(document.body.textContent).toContain('games.boxSnapshots.restoreConfirmDescription {"box":"BoxA"}');
    await click(button("common.cancel"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());

    await click(button("games.boxSnapshots.restore"));
    await click(confirmButton("games.boxSnapshots.restore"));
    expect(mocks.invoke).toHaveBeenCalledWith("restore_box_snapshot", { gameId: "game-1", snapshotId: "snapshot-2" });
    expect(document.body.textContent).toContain("games.boxSnapshots.restoreDone");
  } finally {
    await cleanup();
  }
});

it("tells whether switching adds a version of the state before, and names it for that", async () => {
  const before = { ...local, id: "before", parent: "snapshot-1", automatic: true, label: "Auto-save before switching" };
  const elsewhere = { ...local, id: "snapshot-2", label: "Elsewhere" };
  let changed: boolean | null = false;
  let switched = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions")
      return switched
        ? versions([before, elsewhere, local], { current: "snapshot-2", changed: false })
        : versions([elsewhere, local], { current: "snapshot-1", changed });
    if (command === "restore_box_snapshot") return (switched = true);
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    for (const [value, key] of [
      [null, "restoreMayAddVersion"],
      [false, "restoreAddsNoVersion"],
      [true, "restoreAddsVersion"],
    ] as const) {
      changed = value;
      await act(async () => window.dispatchEvent(new Event("focus")));
      await click(button("games.boxSnapshots.restore"));
      expect(document.body.textContent).toContain(`games.boxSnapshots.${key}`);
      if (value !== true) await click(button("common.cancel"));
    }
    expect(document.body.textContent).not.toContain("games.boxSnapshots.automaticBeforeSwitch");
    await click(confirmButton("games.boxSnapshots.restore"));
    expect(document.body.textContent).toContain("games.boxSnapshots.restoreSavedDone");
    expect(document.body.textContent).toContain("games.boxSnapshots.automaticBeforeSwitch");
  } finally {
    await cleanup();
  }
});

it("offers to discard the changes since the version the box is at", async () => {
  const automatic = { ...local, automatic: true, label: "Auto-save", parent: "snapshot-0" };
  let changed = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions([automatic], { current: "snapshot-1", changed });
    if (command === "restore_box_snapshot") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    expect(button("games.boxSnapshots.restore")).toBeUndefined();
    expect(document.body.textContent).toContain("games.boxSnapshots.unchanged");
    expect(button("games.boxSnapshots.undo").disabled).toBe(true);
    // The user comes back from the game.
    changed = true;
    await act(async () => window.dispatchEvent(new Event("focus")));
    expect(document.body.textContent).toContain("games.boxSnapshots.changed");
    await click(button("games.boxSnapshots.undo"));
    expect(document.body.textContent).toContain("games.boxSnapshots.undoConfirmTitle");
    // Named in the app's language rather than as it is kept.
    expect(document.body.textContent).toContain("games.boxSnapshots.automatic");
    expect(document.body.textContent).not.toContain("Auto-save");
    await click(confirmButton("games.boxSnapshots.undo"));
    expect(mocks.invoke).toHaveBeenCalledWith("restore_box_snapshot", { gameId: "game-1", snapshotId: "snapshot-1" });
    expect(document.body.textContent).toContain("games.boxSnapshots.undoDone");
  } finally {
    await cleanup();
  }
});

it("asks for the snapshot folder while none is set", async () => {
  mocks.invoke.mockRejectedValue("archive_folder_not_set");
  vi.spyOn(console, "error").mockImplementation(() => {});
  const cleanup = await boxVersions();
  try {
    expect(alert()).toBe("games.boxSnapshots.errors.archive_folder_not_set");
    expect(button("games.boxSnapshots.create")).toBeUndefined();
  } finally {
    await cleanup();
  }
});

it("explains known failures", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions();
    if (command === "delete_box_snapshot") throw "box_snapshot_busy";
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  const cleanup = await boxVersions();
  try {
    await click(button("games.boxSnapshots.delete"));
    await click(confirmButton("games.boxSnapshots.delete"));
    expect(alert()).toBe("games.boxSnapshots.errors.box_snapshot_busy");
  } finally {
    await cleanup();
  }
});

it("moves the box to the archive after confirmation and then offers to retrieve it", async () => {
  let present = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions([local], { present });
    if (command === "archive_box") {
      present = false;
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    expect(document.body.textContent).toContain("games.boxSnapshots.archiveDescription");
    expect(button("games.boxSnapshots.retrieve")).toBeUndefined();
    await click(button("games.boxSnapshots.archive"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("archive_box", expect.anything());
    await click(confirmButton("games.boxSnapshots.archive"));
    expect(mocks.invoke).toHaveBeenCalledWith("archive_box", {
      gameId: "game-1",
      label: "games.boxSnapshots.archiveLabel",
    });
    expect(mocks.reloadGameData).toHaveBeenCalled();
    expect(document.body.textContent).toContain("games.boxSnapshots.archived");
    expect(document.body.textContent).toContain('games.boxSnapshots.boxAbsent {"box":"BoxA"}');
    expect(button("games.boxSnapshots.restore")).toBeUndefined();
    expect(button("games.boxSnapshots.create")).toBeUndefined();
    expect(button("games.boxSnapshots.archive")).toBeUndefined();
    expect(button("games.boxSnapshots.retrieve")).toBeDefined();
  } finally {
    await cleanup();
  }
});

it("retrieves or deletes a version of a box not on this PC", async () => {
  let snapshots = [local];
  let unlinked: string[] = [];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions(snapshots, { present: false });
    if (command === "retrieve_archived_snapshot") return { unlinkedGameIds: unlinked };
    if (command === "delete_box_snapshot") {
      snapshots = [];
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await boxVersions();
  try {
    await click(button("games.boxSnapshots.retrieve"));
    expect(document.body.textContent).toContain('games.boxSnapshots.retrieveConfirmDescription {"box":"BoxA"}');
    await click(confirmButton("games.boxSnapshots.retrieve"));
    expect(mocks.invoke).toHaveBeenCalledWith("retrieve_archived_snapshot", { snapshotId: "snapshot-1" });
    expect(mocks.reloadGameData).toHaveBeenCalled();
    expect(document.body.textContent).toContain("games.boxSnapshots.retrieved");

    unlinked = ["game-1"];
    await click(button("games.boxSnapshots.retrieve"));
    await click(confirmButton("games.boxSnapshots.retrieve"));
    expect(document.body.textContent).toContain("games.boxSnapshots.retrievedUnlinked");

    expect(button("games.boxSnapshots.restore")).toBeUndefined();
    await click(button("games.boxSnapshots.delete"));
    await click(confirmButton("games.boxSnapshots.delete"));
    expect(mocks.invoke).toHaveBeenCalledWith("delete_box_snapshot", { snapshotId: "snapshot-1" });
    expect(document.body.textContent).toContain("games.boxSnapshots.empty");
  } finally {
    await cleanup();
  }
});

/** The archive page, keeping the chosen group as the app does. */
function Archive(props: Omit<ComponentProps<typeof ArchiveFeature>, "archiveGroup" | "onSelectArchiveGroup">) {
  const [group, setGroup] = useState<ArchiveGroup | null>(null);
  return <ArchiveFeature {...props} archiveGroup={group} onSelectArchiveGroup={setGroup} />;
}

function tabs() {
  return Array.from(document.querySelectorAll<HTMLElement>('[role="tab"]'));
}

function listedGames() {
  return Array.from(document.querySelectorAll("li"), (item) => item.textContent);
}

it("groups the games of the archive and opens the versions of the chosen one", async () => {
  let saved = true;
  let archiveError: string | null = null;
  const selected: (string | null)[] = [];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_archive")
      return {
        games: [
          { gameId: "game-2", boxName: "BoxB", boxId: null, title: null, saved: true },
          { gameId: "game-1", boxName: "BoxA", boxId: null, title: null, saved },
        ],
        archivedGames: [{ gameId: "game-3", boxName: "BoxC", boxId: "box-c", title: "Game C", saved: true }],
        archiveError,
      };
    if (command === "list_box_versions") return versions();
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(
    <Archive
      archiveGame={null}
      onSelectArchiveGame={(id) => selected.push(id)}
      onOpenGame={() => {}}
      onOpenLaunchSettings={() => {}}
    />,
  );
  try {
    expect(tabs().map((tab) => tab.textContent)).toEqual([
      "archive.groups.saved.title1",
      "archive.groups.archived.title2",
      "archive.groups.notSaved.title0",
    ]);
    expect(listedGames()).toEqual(["cover game-1Game ABoxA"]);
    await click(tabs()[1]);
    // A game not registered here shows the thumbnail its PC put in the snapshot folder.
    expect(listedGames()).toEqual(["cover game-2Game BBoxB", "cover game-3Game CBoxC"]);
    await click(tabs()[2]);
    expect(document.body.textContent).toContain("archive.emptyGroup");
    await click(tabs()[0]);
    await click(document.querySelectorAll<HTMLButtonElement>("li button")[0]);
    expect(selected).toEqual(["game-1"]);
  } finally {
    await cleanup();
  }

  // A game only launched in Sandboxie, and one that may or may not be saved.
  for (const [error, group] of [
    [null, "notSaved"],
    ["archive_unavailable", "onThisPc"],
  ]) {
    saved = false;
    archiveError = error;
    const listed = await render(
      <Archive
        archiveGame={null}
        onSelectArchiveGame={() => {}}
        onOpenGame={() => {}}
        onOpenLaunchSettings={() => {}}
      />,
    );
    try {
      const tab = tabs().find((item) => item.textContent === `archive.groups.${group}.title1`)!;
      await click(tab);
      expect(listedGames()).toEqual(["cover game-1Game ABoxA"]);
    } finally {
      await listed();
    }
  }

  const opened = await render(
    <Archive
      archiveGame="game-1"
      onSelectArchiveGame={(id) => selected.push(id)}
      onOpenGame={() => {}}
      onOpenLaunchSettings={() => {}}
    />,
  );
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_box_versions", { boxName: "BoxA", boxId: null });
    expect(document.body.textContent).toContain("Installed");
    await click(button("archive.back"));
    expect(selected).toEqual(["game-1", null]);
  } finally {
    await opened();
  }
});

it("renames a box, telling why when it cannot", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  let error: string | null = "box_name_used";
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions();
    if (command === "rename_box" && error) throw error;
  });
  const cleanup = await boxVersions();
  try {
    await click(button("games.boxSnapshots.renameBox"));
    expect(button("games.boxSnapshots.renameSave").disabled).toBe(true);
    const input = document.querySelector<HTMLInputElement>('[role="dialog"] input')!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, " BoxB ");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(button("games.boxSnapshots.renameSave"));
    expect(mocks.invoke).toHaveBeenCalledWith("rename_box", { boxName: "BoxA", boxId: null, newName: "BoxB" });
    expect(alert()).toBe("games.boxSnapshots.errors.box_name_used");
    expect(renamed).not.toHaveBeenCalled();
    error = null;
    await click(button("games.boxSnapshots.renameSave"));
    expect(renamed).toHaveBeenCalledOnce();
    expect(document.querySelector('[role="dialog"] input')).toBeNull();
  } finally {
    await cleanup();
  }
});

it("tells when the chosen game has no box of its own", async () => {
  mocks.invoke.mockResolvedValue({ games: [], archivedGames: [], archiveError: "archive_unavailable" });
  const cleanup = await render(
    <Archive
      archiveGame="game-1"
      onSelectArchiveGame={() => {}}
      onOpenGame={() => {}}
      onOpenLaunchSettings={() => {}}
    />,
  );
  try {
    expect(document.body.textContent).toContain("archive.notInOwnBox");
    expect(alert()).toBe("games.boxSnapshots.errors.archive_unavailable");
  } finally {
    await cleanup();
  }
});

it("retrieves an archived game from the newest snapshot that has it", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_archived_snapshots")
      return [{ ...archived, id: "other", games: [{ gameId: "game-2", title: "Game B" }] }, archived];
    if (command === "retrieve_archived_snapshot") return { unlinkedGameIds: [] };
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<ArchivedGameRetrieval gameId="game-1" />);
  try {
    await click(button("games.boxSnapshots.retrieve"));
    expect(mocks.invoke).toHaveBeenCalledWith("retrieve_archived_snapshot", { snapshotId: "archived-1" });
    expect(mocks.reloadGameData).toHaveBeenCalled();
    expect(alert()).toBeUndefined();
  } finally {
    await cleanup();
  }
});

it("tells when an archived game cannot be retrieved", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_archived_snapshots") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<ArchivedGameRetrieval gameId="game-1" />);
  try {
    await click(button("games.boxSnapshots.retrieve"));
    expect(alert()).toBe("games.boxSnapshots.errors.not_in_archive");

    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "list_archived_snapshots") return [archived];
      if (command === "retrieve_archived_snapshot") throw "box_exists";
      throw new Error(`Unexpected command: ${command}`);
    });
    await click(button("games.boxSnapshots.retrieve"));
    expect(alert()).toBe("games.boxSnapshots.errors.box_exists");
  } finally {
    await cleanup();
  }
});

it("goes on saving after the page is left and tells how it went elsewhere", async () => {
  let finish = () => {};
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions();
    if (command === "create_box_snapshot") return new Promise<void>((resolve) => (finish = resolve));
    if (command === "notify_box_operation") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  const closeNotice = await render(<BoxOperationNotice />);
  try {
    const closePage = await boxVersions();
    await type("Cleared");
    await click(button("games.boxSnapshots.create"));
    // The page of the box shows it, so the notice does not.
    expect(document.body.textContent?.match(/games\.boxSnapshots\.running\.create/g)).toHaveLength(1);
    await closePage();
    expect(document.body.textContent).toContain("games.boxSnapshots.running.create");
    expect(document.body.textContent).toContain('games.boxSnapshots.notificationTitle {"box":"BoxA"}');

    await act(async () => finish());
    expect(document.body.textContent).toContain("games.boxSnapshots.created");
    expect(mocks.invoke).toHaveBeenCalledWith("notify_box_operation", {
      title: 'games.boxSnapshots.notificationTitle {"box":"BoxA"}',
      body: "games.boxSnapshots.created",
    });
    await click(button("common.close"));
    expect(document.body.textContent).toBe("");
  } finally {
    await closeNotice();
  }
});

it("shows an operation still going when its page is opened again, and the versions once it ends", async () => {
  let finish = () => {};
  const saved = { ...local, id: "snapshot-2", label: "Cleared", parent: "snapshot-1" };
  let list = [local];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_versions") return versions(list);
    if (command === "create_box_snapshot")
      return new Promise<void>((resolve) => {
        finish = () => {
          list = [saved, local];
          resolve();
        };
      });
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  const closeNotice = await render(<BoxOperationNotice />);
  try {
    const closePage = await boxVersions();
    await type("Cleared");
    await click(button("games.boxSnapshots.create"));
    await closePage();
    const reopen = await boxVersions();
    try {
      expect(document.body.textContent?.match(/games\.boxSnapshots\.running\.create/g)).toHaveLength(1);
      expect(button("games.boxSnapshots.create").disabled).toBe(true);
      await act(async () => finish());
      expect(document.body.textContent).toContain("games.boxSnapshots.created");
      expect(document.body.textContent).toContain("Cleared");
      expect(button("games.boxSnapshots.create").disabled).toBe(false);
      // Seen on its page, so it is neither shown elsewhere nor sent to Windows.
      expect(mocks.invoke).not.toHaveBeenCalledWith("notify_box_operation", expect.anything());
    } finally {
      await reopen();
    }
    expect(document.body.textContent).toBe("");
  } finally {
    await closeNotice();
  }
});

it("tells what to set up instead of listing games while snapshots cannot be used", async () => {
  mocks.invoke.mockResolvedValue({
    games: [{ gameId: "game-1", boxName: "BoxA", boxId: null, title: null, saved: true }],
    archivedGames: [],
    archiveError: null,
  });
  const marks = () => Array.from(document.querySelectorAll("li [role=img]"), (mark) => mark.getAttribute("aria-label"));
  for (const [enabled, archiveFolder, expected] of [
    [false, null, ["archive.setup.notDone", "archive.setup.notDone"]],
    [true, null, ["archive.setup.done", "archive.setup.notDone"]],
    [false, "C:\\Snapshots", ["archive.setup.notDone", "archive.setup.done"]],
  ] as const) {
    mocks.sandboxie = { enabled, archiveFolder };
    for (const archiveGame of [null, "game-1"]) {
      const openSettings = vi.fn();
      const cleanup = await render(
        <Archive
          archiveGame={archiveGame}
          onSelectArchiveGame={() => {}}
          onOpenGame={() => {}}
          onOpenLaunchSettings={openSettings}
        />,
      );
      try {
        expect(tabs()).toEqual([]);
        expect(marks()).toEqual(expected);
        expect(document.body.textContent).toContain("archive.setup.versionsKept");
        expect(mocks.invoke).not.toHaveBeenCalledWith("list_box_versions", expect.anything());
        // Only of use while Sandboxie may not be installed yet.
        const download = button("https://sandboxie-plus.com/downloads/ ");
        expect(Boolean(download)).toBe(!enabled);
        if (download) {
          await click(download);
          expect(mocks.openUrl).toHaveBeenCalledWith("https://sandboxie-plus.com/downloads/");
        }
        await click(button("archive.setup.openSettings"));
        expect(openSettings).toHaveBeenCalled();
      } finally {
        await cleanup();
      }
    }
  }
});
