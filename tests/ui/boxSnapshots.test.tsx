// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { GameBoxSnapshots } from "../../src/features/games/GameBoxSnapshots";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), progress: null as ((event: { payload: unknown }) => void) | null }));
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
}));

const snapshot = { id: "snapshot-1", label: "Installed", createdAt: "2026-01-02T03:04:05Z", size: 3 * 1024 ** 3 };

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

async function render() {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onClose = vi.fn();
  await act(async () => root.render(<GameBoxSnapshots gameId="game-1" onClose={onClose} />));
  return {
    onClose,
    cleanup: async () => {
      await act(async () => root.unmount());
    },
  };
}

function button(text: string): HTMLButtonElement {
  return Array.from(document.querySelectorAll("button")).find((item) => item.textContent === text)!;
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

it("lists the box's snapshots and names the other games that use the box", async () => {
  mocks.invoke.mockResolvedValue(list([snapshot], ["game-1", "game-2"]));
  const { cleanup } = await render();
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_box_snapshots", { gameId: "game-1" });
    const text = document.body.textContent!;
    expect(text).toContain("Installed");
    expect(text).toContain("3 GB");
    expect(text).toContain('games.boxSnapshots.sharedBox {"games":"Game B"}');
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
  const { cleanup } = await render();
  try {
    expect(document.body.textContent).toContain("games.boxSnapshots.empty");
    await click(button("games.boxSnapshots.create"));
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("games.boxSnapshots.errors.invalid_label");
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
  const { cleanup } = await render();
  try {
    await click(button("games.boxSnapshots.restore"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());
    expect(document.body.textContent).toContain('games.boxSnapshots.restoreConfirmDescription {"box":"BoxA"}');
    await click(button("common.cancel"));
    expect(mocks.invoke).not.toHaveBeenCalledWith("restore_box_snapshot", expect.anything());

    await click(button("games.boxSnapshots.restore"));
    const confirm = Array.from(document.querySelectorAll("button")).filter(
      (item) => item.textContent === "games.boxSnapshots.restore",
    );
    await click(confirm[confirm.length - 1]);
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
  const { cleanup } = await render();
  try {
    await click(button("games.boxSnapshots.delete"));
    const confirm = Array.from(document.querySelectorAll("button")).filter(
      (item) => item.textContent === "games.boxSnapshots.delete",
    );
    await click(confirm[confirm.length - 1]);
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("games.boxSnapshots.errors.box_snapshot_busy");
  } finally {
    await cleanup();
  }
});

it("tells when the game is not launched in Sandboxie", async () => {
  mocks.invoke.mockRejectedValue("not_sandboxed");
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { cleanup } = await render();
  try {
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("games.boxSnapshots.errors.not_sandboxed");
    expect(button("games.boxSnapshots.create")).toBeUndefined();
  } finally {
    await cleanup();
  }
});
