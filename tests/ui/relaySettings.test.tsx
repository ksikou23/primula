// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { RelaySettings } from "../../src/features/settings/remote/RelaySettings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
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

it("connects with an admin PIN, manages the relay's devices, and stops managing it", async () => {
  let relay: string | null = null;
  let devices = [
    { id: "0123456789abcdef0123456789abcdef", name: "Phone", kind: "device", unlock: "none" },
    { id: "fedcba9876543210fedcba9876543210", name: "Desk PC", kind: "admin", unlock: "none" },
  ];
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
    if (command === "list_remote_peers") return [];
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
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === text)!;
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
    await type("#relay-pin", "000000");
    await act(async () => button("relayAdmin.pair").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("relayAdmin.errors.relay_pairing_failed");
    await type("#relay-pin", "123456");
    await act(async () => button("relayAdmin.pair").click());
    expect(mocks.invoke).toHaveBeenCalledWith("pair_managed_relay", { origin: RELAY, pin: "123456" });
    expect(container.textContent).toContain(`relayAdmin.origin: ${RELAY}`);
    expect(container.textContent).toContain("relayAdmin.version: 0.2.0");

    // The relay's devices, where admin PCs have no lock and admin PINs replace hub PINs.
    expect(container.textContent).toContain("Phone");
    expect(container.textContent).toContain("relayAdmin.adminDevice");
    expect(container.textContent.match(/remoteAdmin\.requirePasskey/g)).toHaveLength(1);
    expect(container.textContent).not.toContain("remoteAdmin.createHubPin");
    await act(async () => button("relayAdmin.createAdminPin").click());
    expect(mocks.invoke).toHaveBeenCalledWith("begin_remote_pairing", { kind: "admin", relay: true });
    expect(container.textContent).toContain("relayAdmin.adminPin: 654321");
    await act(async () => button("remoteAdmin.revoke").click());
    expect(mocks.invoke).toHaveBeenCalledWith("revoke_remote_device", {
      id: "0123456789abcdef0123456789abcdef",
      relay: true,
    });
    expect(container.textContent).not.toContain("Phone");
    expect(mocks.invoke).toHaveBeenCalledWith("list_remote_events", {
      warningsOnly: false,
      beforeId: null,
      relay: true,
    });

    await act(async () => button("relayAdmin.forget").click());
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
