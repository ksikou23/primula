// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { ArchivedGameRetrieval } from "../../src/features/games/ArchivedGameRetrieval";
import { GameBoxSnapshots } from "../../src/features/games/GameBoxSnapshots";
import { SandboxieArchives } from "../../src/features/settings/launch/SandboxieArchives";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  progress: null as ((event: { payload: unknown }) => void) | null,
  archiveFolder: null as string | null,
  reloadGameData: vi.fn(async () => {}),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, handler: (event: { payload: unknown }) => void) => {
    mocks.progress = handler;
    return () => {
      mocks.progress = null;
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
  useGameData: () => ({ data: { gamesById: new Map([["game-2", { gameId: "game-2", title: "Game B" }]]) } }),
  reloadGameData: mocks.reloadGameData,
}));
vi.mock("../../src/settings", () => ({
  useSettingsSnapshot: () => ({
    sandboxie: {
      enabled: true,
      installDir: null,
      defaultBox: "DefaultBox",
      keepVolume: true,
      archiveFolder: mocks.archiveFolder,
    },
  }),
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
  mocks.invoke.mockReset();
  mocks.reloadGameData.mockClear();
  mocks.archiveFolder = null;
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
  return Array.from(document.querySelectorAll("button")).filter((item) => item.textContent === text);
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

function list(snapshots = [snapshot], gameIds = ["game-1"]) {
  return { boxName: "BoxA", gameIds, snapshots };
}

function alert() {
  return document.querySelector('[role="alert"]')?.textContent;
}

it("lists the box's snapshots and names the other games that use the box", async () => {
  mocks.invoke.mockResolvedValue(list([snapshot], ["game-1", "game-2"]));
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_box_snapshots", { gameId: "game-1" });
    const text = document.body.textContent!;
    expect(text).toContain("Installed");
    expect(text).toContain("3 GB");
    expect(text).toContain('games.boxSnapshots.sharedBox {"games":"Game B"}');
    // Moving to the archive is offered only once an archive folder is set.
    expect(button("games.boxSnapshots.archive")).toBeUndefined();
  } finally {
    await cleanup();
  }
});

it("draws the snapshots as a tree and marks the one the box is at", async () => {
  const branch = { ...snapshot, id: "snapshot-2", label: "Route B", parent: "snapshot-1", computer: "PC-B" };
  mocks.invoke.mockResolvedValue({ ...list([branch, snapshot]), current: "snapshot-2" });
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    const current = document.querySelector("li[data-current]");
    expect(current?.textContent).toContain("Route B");
    expect(current?.textContent).toContain("games.boxSnapshots.current");
    expect(current?.textContent).toContain("PC-B");
    expect(document.querySelectorAll("li[data-current]")).toHaveLength(1);
    // The line from the newer snapshot reaches the older one.
    expect(document.querySelectorAll("li svg line")).toHaveLength(2);
  } finally {
    await cleanup();
  }
});

it("saves a snapshot with the entered name and shows its progress", async () => {
  let finish: () => void = () => {};
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_snapshots") return list([]);
    if (command === "create_box_snapshot") {
      await new Promise<void>((resolve) => (finish = resolve));
      return snapshot;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    expect(document.body.textContent).toContain("games.boxSnapshots.empty");
    await click(button("games.boxSnapshots.create"));
    expect(alert()).toBe("games.boxSnapshots.errors.invalid_label");
    expect(mocks.invoke).not.toHaveBeenCalledWith("create_box_snapshot", expect.anything());

    await type("  Installed  ");
    await click(button("games.boxSnapshots.create"));
    expect(mocks.invoke).toHaveBeenCalledWith("create_box_snapshot", { gameId: "game-1", label: "Installed" });
    expect(button("games.boxSnapshots.create").disabled).toBe(true);
    await act(async () => mocks.progress?.({ payload: { boxName: "BoxA", done: 512 * 1024 ** 2, total: 1024 ** 3 } }));
    expect(document.querySelector('[role="status"]')?.textContent).toContain('"percent":50');

    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "list_box_snapshots") return list();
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

it("restores a snapshot only after confirmation", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_snapshots") return list();
    if (command === "restore_box_snapshot") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    await click(button("games.boxSnapshots.restore"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());
    expect(document.body.textContent).toContain('games.boxSnapshots.restoreConfirmDescription {"box":"BoxA"}');
    await click(button("common.cancel"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());

    await click(button("games.boxSnapshots.restore"));
    await click(confirmButton("games.boxSnapshots.restore"));
    expect(mocks.invoke).toHaveBeenCalledWith("restore_box_snapshot", { gameId: "game-1", snapshotId: "snapshot-1" });
    expect(document.body.textContent).toContain("games.boxSnapshots.restored");
  } finally {
    await cleanup();
  }
});

it("explains known failures", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_snapshots") return list();
    if (command === "delete_box_snapshot") throw "box_snapshot_busy";
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    await click(button("games.boxSnapshots.delete"));
    await click(confirmButton("games.boxSnapshots.delete"));
    expect(alert()).toBe("games.boxSnapshots.errors.box_snapshot_busy");
  } finally {
    await cleanup();
  }
});

it("tells when the game is not launched in Sandboxie", async () => {
  mocks.invoke.mockRejectedValue("not_sandboxed");
  vi.spyOn(console, "error").mockImplementation(() => {});
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    expect(alert()).toBe("games.boxSnapshots.errors.not_sandboxed");
    expect(button("games.boxSnapshots.create")).toBeUndefined();
  } finally {
    await cleanup();
  }
});

it("moves the box to the archive after confirmation", async () => {
  mocks.archiveFolder = "\\\\NAS\\Primula";
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_box_snapshots") return list();
    if (command === "archive_box") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    expect(document.body.textContent).toContain(
      `games.boxSnapshots.archiveDescription ${JSON.stringify({ folder: "\\\\NAS\\Primula" })}`,
    );
    await click(button("games.boxSnapshots.archive"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("archive_box", expect.anything());
    await click(confirmButton("games.boxSnapshots.archive"));
    expect(mocks.invoke).toHaveBeenCalledWith("archive_box", {
      gameId: "game-1",
      label: "games.boxSnapshots.archiveLabel",
    });
    expect(document.body.textContent).toContain("games.boxSnapshots.archived");
    expect(button("games.boxSnapshots.restore")).toBeUndefined();
  } finally {
    await cleanup();
  }
});

it("does not offer to move the default box to the archive", async () => {
  mocks.archiveFolder = "\\\\NAS\\Primula";
  mocks.invoke.mockResolvedValue({ ...list(), boxName: "defaultbox" });
  const cleanup = await render(<GameBoxSnapshots gameId="game-1" onClose={() => {}} />);
  try {
    expect(document.body.textContent).toContain("Installed");
    expect(button("games.boxSnapshots.archive")).toBeUndefined();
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

it("lists the archive and retrieves or deletes its snapshots after confirmation", async () => {
  let snapshots = [archived];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_archived_snapshots") return snapshots;
    if (command === "retrieve_archived_snapshot") return { unlinkedGameIds: [] };
    if (command === "delete_archived_snapshot") {
      snapshots = [];
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<SandboxieArchives />);
  try {
    expect(document.body.textContent).toContain("Game A");
    expect(document.body.textContent).toContain("When archived · BoxA");

    await click(button("games.boxSnapshots.retrieve"));
    await click(confirmButton("games.boxSnapshots.retrieve"));
    expect(mocks.invoke).toHaveBeenCalledWith("retrieve_archived_snapshot", { snapshotId: "archived-1" });
    expect(mocks.reloadGameData).toHaveBeenCalled();
    expect(document.body.textContent).toContain("games.boxSnapshots.retrieved");

    await click(button("games.boxSnapshots.delete"));
    expect(document.body.textContent).toContain('games.boxSnapshots.deleteArchivedConfirmDescription {"box":"BoxA"}');
    await click(confirmButton("games.boxSnapshots.delete"));
    expect(mocks.invoke).toHaveBeenCalledWith("delete_archived_snapshot", { snapshotId: "archived-1" });
    expect(document.body.textContent).toContain("games.boxSnapshots.archiveEmpty");
  } finally {
    await cleanup();
  }
});

it("tells when retrieved games could not be linked", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "list_archived_snapshots") return [archived];
    if (command === "retrieve_archived_snapshot") return { unlinkedGameIds: ["game-1"] };
    throw new Error(`Unexpected command: ${command}`);
  });
  const cleanup = await render(<SandboxieArchives />);
  try {
    await click(button("games.boxSnapshots.retrieve"));
    await click(confirmButton("games.boxSnapshots.retrieve"));
    expect(document.body.textContent).toContain("games.boxSnapshots.retrievedUnlinked");
  } finally {
    await cleanup();
  }
});
