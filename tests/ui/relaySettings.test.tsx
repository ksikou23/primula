// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { RelaySettings } from "../../src/features/settings/remote/RelaySettings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openUrl: vi.fn() }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key),
    i18n: { language: "en" },
  }),
}));
vi.mock("../../src/gameData", () => ({ useGameData: () => ({ data: { gamesById: new Map() } }) }));

afterEach(() => {
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
});

const RELAY = "https://relay.tailnet.ts.net";

/** Confirms in the dialog that a removal button opens. */
async function confirm() {
  const buttons = document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button');
  await act(async () => buttons[buttons.length - 1].click());
}

it("connects with an admin PIN, manages the relay's devices, and stops managing it", async () => {
  let relay: string | null = null;
  let devices = [
    { id: "0123456789abcdef0123456789abcdef", name: "Phone", kind: "device", unlock: "none" },
    { id: "fedcba9876543210fedcba9876543210", name: "Desk PC", kind: "admin", unlock: "none" },
  ];
  let peers: { id: string; name: string; origin: string; status: string }[] = [];
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "get_managed_relay") return relay;
    if (command === "pair_managed_relay") {
      if (args!.pin !== "123456") throw "relay_pairing_failed";
      relay = RELAY;
      return relay;
    }
    if (command === "forget_managed_relay") {
      relay = null;
      return;
    }
    if (command === "get_managed_relay_version") return "0.2.0";
    if (args?.relay !== true) throw new Error(`Not sent to the relay: ${command}`);
    if (command === "list_remote_devices") return devices;
    if (command === "list_remote_passkeys") return [];
    if (command === "list_remote_peers") return peers;
    if (command === "add_remote_peer") {
      if (args.pin !== "123456") throw "peer_rejected";
      peers = [{ id: "peer", name: "Game PC", origin: String(args.origin), status: "ok" }];
      return;
    }
    if (command === "accept_remote_passkey") return { expires_in_seconds: 300 };
    if (command === "get_remote_last_connected") return {};
    if (command === "list_remote_events") return { events: [], more: false };
    if (command === "begin_remote_pairing") return { pin: "654321", expires_in_seconds: 300 };
    if (command === "revoke_remote_device") {
      devices = devices.filter((device) => device.id !== args.id);
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === text && !item.closest("[hidden]"),
    )!;
  const type = async (selector: string, value: string) => {
    const input = container.querySelector<HTMLInputElement>(selector)!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  try {
    await act(async () => root.render(<RelaySettings />));
    expect(container.textContent).toContain("sudo primula-relay admin-pin");
    await type("#relay-origin", RELAY);
    expect(container.querySelector<HTMLInputElement>("#relay-pin")?.maxLength).toBe(6);
    await type("#relay-pin", "000000");
    await act(async () => button("relayAdmin.pair").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("relayAdmin.errors.relay_pairing_failed");
    await type("#relay-pin", "123456");
    await act(async () => button("relayAdmin.pair").click());
    expect(mocks.invoke).toHaveBeenCalledWith("pair_managed_relay", { origin: RELAY, pin: "123456" });
    expect(container.textContent).toContain(RELAY);
    expect(container.textContent).toContain("relayAdmin.connected");
    expect(container.textContent).toContain("v0.2.0");

    // The devices people use are apart from the admin PCs, which have no lock.
    expect(container.textContent).toContain("Phone");
    expect(container.textContent).not.toContain("Desk PC");
    expect(container.textContent.match(/remoteAdmin\.requirePasskey/g)).toHaveLength(1);
    expect(container.textContent).not.toContain("relayAdmin.pairingSteps");
    await act(async () => button("relayAdmin.addDevice").click());
    expect(mocks.invoke).toHaveBeenCalledWith("begin_remote_pairing", { kind: "device", relay: true });
    expect(container.textContent).toContain("relayAdmin.pairingSteps");
    expect(container.textContent).toContain("remoteAdmin.pin: 654321");

    // The PIN is used up once another device is registered.
    devices = [
      ...devices,
      { id: "00112233445566778899aabbccddeeff", name: "Tablet", kind: "device", unlock: "passkey" },
    ];
    await act(async () => button("relayAdmin.addPasskey").click());
    expect(container.textContent).toContain("Tablet");
    // Only the device that confirms with a passkey is marked.
    const marks = container.querySelectorAll('summary [aria-label="remoteAdmin.requirePasskey"]');
    expect(Array.from(marks).map((mark) => mark.closest("summary")?.textContent)).toEqual([
      expect.stringContaining("Tablet"),
    ]);
    expect(container.textContent).not.toContain("654321");

    await act(async () => button("remoteAdmin.revoke").click());
    expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain("remoteAdmin.confirm.revokeDevice");
    await act(async () => document.querySelector<HTMLButtonElement>('[role="alertdialog"] button')!.click());
    expect(document.querySelector('[role="alertdialog"]')).toBeNull();
    expect(mocks.invoke).not.toHaveBeenCalledWith("revoke_remote_device", expect.anything());
    await act(async () => button("remoteAdmin.revoke").click());
    await confirm();
    expect(mocks.invoke).toHaveBeenCalledWith("revoke_remote_device", {
      id: "0123456789abcdef0123456789abcdef",
      relay: true,
    });
    expect(container.textContent).not.toContain("Phone");

    // A wrong PIN keeps what was entered for the PC.
    await act(async () => button("relayAdmin.tabs.peers").click());
    expect(container.querySelector("#peer-origin")).toBeNull();
    await act(async () => button("relayAdmin.addPeer").click());
    await type("#peer-origin", "https://desk.tailnet.ts.net");
    expect(container.querySelector<HTMLInputElement>("#peer-pin")?.maxLength).toBe(6);
    await type("#peer-pin", "000000");
    await act(async () => button("remoteAdmin.addPeer").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.peerError.peer_rejected");
    expect(container.querySelector<HTMLInputElement>("#peer-origin")?.value).toBe("https://desk.tailnet.ts.net");
    await type("#peer-pin", "123456");
    await act(async () => button("remoteAdmin.addPeer").click());
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector("#peer-origin")).toBeNull();
    expect(container.textContent).toContain("Game PC");

    expect(mocks.invoke).not.toHaveBeenCalledWith("list_remote_events", expect.anything());
    await act(async () => button("remoteAdmin.auditLog.title").click());
    expect(mocks.invoke).toHaveBeenCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: null,
      relay: true,
    });

    await act(async () => button("relayAdmin.tabs.admin").click());
    expect(container.textContent).toContain("Desk PC");
    await act(async () => button("relayAdmin.addAdmin").click());
    expect(mocks.invoke).toHaveBeenCalledWith("begin_remote_pairing", { kind: "admin", relay: true });
    expect(container.textContent).toContain("relayAdmin.adminPin: 654321");
    await act(async () => button("remoteAdmin.revoke").click());
    expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain("remoteAdmin.confirm.revokeAdmin");
    await act(async () => document.querySelector<HTMLButtonElement>('[role="alertdialog"] button')!.click());
    expect(container.textContent).toContain("Desk PC");

    await act(async () => button("relayAdmin.forget").click());
    await confirm();
    expect(mocks.invoke).toHaveBeenCalledWith("forget_managed_relay");
    expect(container.querySelector("#relay-origin")).not.toBeNull();
    expect(container.textContent).not.toContain("Desk PC");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["relay_invalid_response", true],
  ["relay_unreachable", false],
])("asks to update the relay only when it is too old to tell its version (%s)", async (error, shown) => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_managed_relay") return RELAY;
    if (command === "get_managed_relay_version") throw error;
    if (command === "get_remote_last_connected") return {};
    if (command === "list_remote_events") return { events: [], more: false };
    return [];
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RelaySettings />));
    expect(container.textContent).toContain(RELAY);
    expect(container.textContent?.includes("relayAdmin.versionUnknown")).toBe(shown);
  } finally {
    await act(async () => root.unmount());
  }
});

it("links to the relay's packages and copies the commands to run on it", async () => {
  mocks.invoke.mockResolvedValue(null);
  mocks.openUrl.mockResolvedValue(undefined);
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  const root = createRoot(container);
  const buttons = (text: string) =>
    Array.from(container.querySelectorAll("button")).filter((item) => item.textContent?.includes(text));
  try {
    await act(async () => root.render(<RelaySettings />));
    await act(async () => buttons("/releases")[0].click());
    expect(mocks.openUrl).toHaveBeenCalledWith(expect.stringContaining("/releases?q=primula-relay"));
    const copy = buttons("remoteAdmin.copyCommand");
    await act(async () => copy[0].click());
    expect(writeText).toHaveBeenLastCalledWith("sudo primula-relay setup");
    expect(container.querySelector('[role="status"]')?.textContent).toBe("remoteAdmin.commandCopied");
    await act(async () => copy[1].click());
    expect(writeText).toHaveBeenLastCalledWith("sudo primula-relay admin-pin");
  } finally {
    await act(async () => root.unmount());
    vi.unstubAllGlobals();
  }
});

it("clears a connection error once the relay answers again", async () => {
  let reachable = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_managed_relay") return RELAY;
    if (!reachable) throw "relay_unreachable";
    if (command === "get_managed_relay_version") return "0.3.0";
    if (command === "get_remote_last_connected") return {};
    return [];
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RelaySettings />));
    expect(container.textContent).toContain("relayAdmin.disconnected");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("relayAdmin.errors.relay_unreachable");
    reachable = true;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(container.textContent).toContain("relayAdmin.connected");
    expect(container.textContent).toContain("v0.3.0");
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    vi.useRealTimers();
  }
});
