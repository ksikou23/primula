// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { RemoteAuditLog, type RemoteEvent } from "../../src/features/settings/remote/RemoteAuditLog";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key),
    i18n: { language: "en" },
  }),
}));
vi.mock("../../src/gameData", () => ({
  useGameData: () => ({ data: { gamesById: new Map([["game-1", { gameId: "game-1", title: "Game A" }]]) } }),
}));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
});

const base = { deviceId: null, deviceName: null, detail: null, count: 1, severity: "info" } as const;
const events: RemoteEvent[] = [
  {
    ...base,
    id: 5,
    occurredAt: 50,
    kind: "operation",
    deviceId: "a",
    deviceName: "Phone",
    source: "100.64.0.5",
    detail: { action: "launch", game_id: "game-1", pc: "pc-b", result: "game_not_running" },
  },
  {
    ...base,
    id: 4,
    occurredAt: 40,
    kind: "stream_connected",
    deviceId: "a",
    deviceName: "Phone",
    source: "192.0.2.23",
    detail: { port: 50001, candidate_type: "prflx", protocol: "udp", local_address: "192.0.2.1" },
  },
  {
    ...base,
    id: 3,
    occurredAt: 30,
    severity: "warning",
    kind: "invalid_credential",
    source: "local",
    count: 4,
  },
  { ...base, id: 2, occurredAt: 20, kind: "revoked", deviceId: "b", source: "pc" },
  { ...base, id: 6, occurredAt: 15, kind: "stream_ended", source: "pc", detail: { reason: "window_closed" } },
  {
    ...base,
    id: 1,
    occurredAt: 10,
    severity: "warning",
    kind: "pair_failed",
    source: "100.64.0.6",
    detail: { reason: "incorrect_pin" },
  },
];

async function render(relay = false) {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => root.render(<RemoteAuditLog relay={relay} />));
  return {
    container,
    async unmount() {
      await act(async () => root.unmount());
      container.remove();
    },
  };
}

it("describes each event with its device, source and outcome", async () => {
  mocks.invoke.mockResolvedValue({ events, more: false });
  const view = await render();
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: null,
      relay: false,
    });
    const rows = Array.from(view.container.querySelectorAll("li")).map((row) => row.textContent);
    expect(rows[0]).toContain("remoteAdmin.auditLog.actions.launch");
    expect(rows[0]).toContain("Phone");
    expect(rows[0]).toContain('remoteAdmin.auditLog.game {"title":"Game A"}');
    expect(rows[0]).toContain('remoteAdmin.auditLog.pc {"name":"pc-b"}');
    expect(rows[0]).toContain('remoteAdmin.auditLog.failed {"reason":"game_not_running"}');
    expect(rows[1]).toContain(
      'remoteAdmin.auditLog.route {"address":"192.0.2.23","port":50001,"type":"prflx","protocol":"udp"}',
    );
    expect(rows[2]).toContain("remoteAdmin.auditLog.warning");
    expect(rows[2]).toContain("remoteAdmin.auditLog.sources.local");
    expect(rows[2]).toContain('remoteAdmin.auditLog.repeated {"count":4}');
    expect(rows[3]).toContain("remoteAdmin.auditLog.unknownDevice");
    expect(rows[3]).toContain("remoteAdmin.auditLog.sources.pc");
    expect(rows[4]).toContain("remoteAdmin.auditLog.kinds.stream_ended");
    expect(rows[4]).toContain("remoteAdmin.auditLog.streamEndReasons.window_closed");
    expect(rows[5]).toContain("remoteAdmin.auditLog.pairFailures.incorrect_pin");
    expect(rows[5]).toContain("100.64.0.6");
  } finally {
    await view.unmount();
  }
});

it("filters warnings, reloads, and reports load failures", async () => {
  mocks.invoke.mockResolvedValue({ events: [], more: false });
  vi.spyOn(console, "error").mockImplementation(() => {});
  const view = await render();
  try {
    expect(view.container.textContent).toContain("remoteAdmin.auditLog.empty");
    const checkbox = view.container.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    await act(async () => checkbox.click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("list_remote_events", {
      warningsOnly: true,
      beforeId: null,
      relay: false,
    });
    mocks.invoke.mockRejectedValueOnce(new Error("failed"));
    const reload = Array.from(view.container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes("remoteAdmin.auditLog.refresh"),
    )!;
    await act(async () => reload.click());
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
    expect(view.container.querySelector('[role="alert"]')?.textContent).toBe("remoteAdmin.auditLog.loadError");
  } finally {
    await view.unmount();
  }
});

it("groups events under their dates and loads older pages", async () => {
  const at = (day: number, hour: number) => new Date(2026, 0, day, hour).getTime() / 1000;
  const event = (id: number, occurredAt: number): RemoteEvent => ({
    ...base,
    id,
    occurredAt,
    kind: "connected",
    source: "pc",
  });
  mocks.invoke
    .mockResolvedValueOnce({ events: [event(4, at(3, 9)), event(3, at(2, 22))], more: true })
    .mockResolvedValueOnce({ events: [event(2, at(2, 8)), event(1, at(1, 23))], more: false });
  const view = await render();
  const headings = () => Array.from(view.container.querySelectorAll("h4")).map((heading) => heading.textContent);
  const dates = (...days: number[]) =>
    days.map((day) => new Intl.DateTimeFormat("en", { dateStyle: "full" }).format(new Date(2026, 0, day)));
  const loadMore = () =>
    Array.from(view.container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes("remoteAdmin.auditLog.loadMore"),
    );
  try {
    expect(headings()).toEqual(dates(3, 2));
    await act(async () => loadMore()!.click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: 3,
      relay: false,
    });
    // The older page continues the last day instead of repeating its heading.
    expect(headings()).toEqual(dates(3, 2, 1));
    expect(view.container.querySelectorAll("li")).toHaveLength(4);
    expect(loadMore()).toBeUndefined();
  } finally {
    await view.unmount();
  }
});

it("reads a relay's log from the relay, naming the admin PC behind each change", async () => {
  mocks.invoke.mockResolvedValue({
    events: [
      {
        ...base,
        id: 2,
        occurredAt: 20,
        kind: "admin_command",
        deviceId: "admin",
        deviceName: "Desk PC",
        source: "100.64.0.7",
        detail: { action: "revoke", ok: false },
      },
      { ...base, id: 1, occurredAt: 10, kind: "peer_added", deviceName: "pc-b", source: "pc" },
    ],
    more: false,
  });
  const view = await render(true);
  try {
    expect(mocks.invoke).toHaveBeenCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: null,
      relay: true,
    });
    const rows = Array.from(view.container.querySelectorAll("li")).map((row) => row.textContent);
    expect(rows[0]).toContain("remoteAdmin.auditLog.kinds.admin_command");
    expect(rows[0]).toContain("Desk PC");
    expect(rows[0]).toContain("relayAdmin.adminActions.revoke");
    expect(rows[0]).toContain("relayAdmin.adminActionFailed");
    // What the log records as the PC's own actions are the relay's.
    expect(rows[1]).toContain("remoteAdmin.auditLog.kinds.peer_added");
    expect(rows[1]).toContain("relayAdmin.relaySource");
  } finally {
    await view.unmount();
  }
});

it("shows what was recorded before and after a warning while only warnings are listed", async () => {
  const log = Array.from({ length: 20 }, (_, index): RemoteEvent => {
    const id = 20 - index;
    const warning = id === 10 || id === 1;
    return {
      ...base,
      id,
      occurredAt: id * 10,
      severity: warning ? "warning" : "info",
      kind: warning ? "pair_failed" : "connected",
      source: `source-${id}`,
    };
  });
  mocks.invoke.mockImplementation(
    async (_: string, { warningsOnly, beforeId }: { warningsOnly: boolean; beforeId: number | null }) => ({
      events: log.filter(
        (event) =>
          (!warningsOnly || event.severity === "warning") &&
          (beforeId === null || event.id < beforeId) &&
          // Nothing but the warning itself remains around the oldest one.
          (beforeId !== 7 || event.id === 1),
      ),
      more: false,
    }),
  );
  const view = await render(true);
  const toggles = () => Array.from(view.container.querySelectorAll<HTMLButtonElement>("button[aria-expanded]"));
  try {
    expect(toggles()).toHaveLength(0);
    await act(async () => view.container.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    expect(toggles()).toHaveLength(2);

    await act(async () => toggles()[0].click());
    expect(mocks.invoke).toHaveBeenLastCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: 16,
      relay: true,
    });
    const around = Array.from(view.container.querySelectorAll("li li"));
    expect(around.map((row) => row.textContent?.match(/source-(\d+)/)?.[1])).toEqual(
      [15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5].map(String),
    );
    expect(around.filter((row) => row.getAttribute("aria-current")).map((row) => row.textContent)).toEqual([
      expect.stringContaining("source-10"),
    ]);
    await act(async () => toggles()[0].click());
    expect(view.container.querySelectorAll("li li")).toHaveLength(0);

    await act(async () => toggles()[1].click());
    expect(view.container.textContent).toContain("remoteAdmin.auditLog.contextEmpty");
  } finally {
    await view.unmount();
  }
});
