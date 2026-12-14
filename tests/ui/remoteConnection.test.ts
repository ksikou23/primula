import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  calculateReceivedBitrates,
  connectRemote,
  type RemoteConnectionEvents,
} from "../../src/features/remote/remoteConnection";

class FakeSocket {
  static OPEN = 1;
  static instances: FakeSocket[] = [];
  readyState = FakeSocket.OPEN;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;
  sent: unknown[] = [];
  close = vi.fn(() => {
    this.readyState = 3;
  });

  constructor(public url: URL) {
    FakeSocket.instances.push(this);
  }

  send(message: string) {
    this.sent.push(JSON.parse(message));
  }

  receive(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) });
  }
}

class FakeChannel {
  label = "primula-input";
  readyState = "open";
  bufferedAmount = 0;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  send = vi.fn();
  close = vi.fn();
}

class FakePeer {
  static instances: FakePeer[] = [];
  connectionState = "new";
  remoteDescription: RTCSessionDescriptionInit | null = null;
  localDescription: RTCSessionDescriptionInit | null = null;
  ontrack: ((event: { track: unknown }) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  onicecandidate: ((event: { candidate: { toJSON: () => RTCIceCandidateInit } | null }) => void) | null = null;
  ondatachannel: ((event: { channel: FakeChannel }) => void) | null = null;
  close = vi.fn();
  getStats = vi.fn(async () => new Map<string, object>());
  addIceCandidate = vi.fn(async (_candidate: RTCIceCandidateInit) => {});
  setRemoteDescription = vi.fn(async (description: RTCSessionDescriptionInit) => {
    this.remoteDescription = description;
  });
  createAnswer = vi.fn(async () => ({ type: "answer", sdp: "answer" }));
  setLocalDescription = vi.fn(async (description: RTCSessionDescriptionInit) => {
    this.localDescription = description;
  });

  constructor() {
    FakePeer.instances.push(this);
  }
}

function events(): RemoteConnectionEvents {
  return {
    onTrack: vi.fn(),
    onConnectionState: vi.fn(),
    onInputState: vi.fn(),
    onControlChannel: vi.fn(),
    onInputResult: vi.fn(),
    onDialog: vi.fn(),
    onStreamIdentity: vi.fn(),
    onStreamSwitched: vi.fn(),
    onError: vi.fn(),
  };
}

async function flush() {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  FakeSocket.instances = [];
  FakePeer.instances = [];
  vi.stubGlobal("window", { location: { href: "https://host.example.ts.net/" } });
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("RTCPeerConnection", FakePeer);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("remote WebRTC connection", () => {
  it("extracts received audio and video byte counters", async () => {
    const connection = connectRemote(events());
    FakePeer.instances[0].getStats.mockResolvedValue(
      new Map([
        [
          "video",
          {
            id: "video",
            type: "inbound-rtp",
            kind: "video",
            bytesReceived: 2000,
            timestamp: 1000,
            packetsLost: 12,
            nackCount: 3,
            pliCount: 1,
            framesDropped: 0,
          },
        ],
        ["audio", { id: "audio", type: "inbound-rtp", mediaType: "audio", bytesReceived: 100, timestamp: 1000 }],
        ["other", { id: "other", type: "outbound-rtp", kind: "video", bytesReceived: 123, timestamp: 1000 }],
      ]),
    );
    await expect(connection.getReceivedStats()).resolves.toEqual({
      samples: [
        { id: "video", kind: "video", bytes: 2000, timestamp: 1000 },
        { id: "audio", kind: "audio", bytes: 100, timestamp: 1000 },
      ],
      remoteAddress: null,
      video: { packetsLost: 12, nackCount: 3, pliCount: 1, freezeCount: null, framesDropped: 0 },
    });
    connection.close();
  });

  it("reports only the selected remote ICE candidate address", async () => {
    const connection = connectRemote(events());
    const report = new Map<string, object>([
      ["transport", { type: "transport", selectedCandidatePairId: "selected" }],
      ["selected", { type: "candidate-pair", remoteCandidateId: "remote" }],
      ["remote", { type: "remote-candidate", address: "100.101.102.103" }],
      ["other", { type: "candidate-pair", remoteCandidateId: "other-remote", state: "succeeded", nominated: true }],
      ["other-remote", { type: "remote-candidate", address: "192.168.1.10" }],
    ]);
    FakePeer.instances[0].getStats.mockResolvedValue(report);
    await expect(connection.getReceivedStats()).resolves.toEqual({
      samples: [],
      video: null,
      remoteAddress: "100.101.102.103",
    });
    report.set("remote", { type: "remote-candidate", ip: "host.local" });
    await expect(connection.getReceivedStats()).resolves.toEqual({
      samples: [],
      video: null,
      remoteAddress: "host.local",
    });
    report.set("remote", { type: "remote-candidate" });
    await expect(connection.getReceivedStats()).resolves.toEqual({ samples: [], video: null, remoteAddress: null });
    report.set("remote", { type: "remote-candidate", address: "192.168.1.10" });
    report.set("other-transport", { type: "transport", selectedCandidatePairId: "other" });
    await expect(connection.getReceivedStats()).resolves.toEqual({ samples: [], video: null, remoteAddress: null });
    connection.close();
  });

  it("calculates media bitrates over actual sample times and resets changed streams", () => {
    const previous = [
      { id: "v", kind: "video" as const, bytes: 1000, timestamp: 1000 },
      { id: "a", kind: "audio" as const, bytes: 100, timestamp: 1000 },
    ];
    expect(
      calculateReceivedBitrates(previous, [
        { id: "v", kind: "video", bytes: 501000, timestamp: 2000 },
        { id: "a", kind: "audio", bytes: 16100, timestamp: 2000 },
      ]),
    ).toEqual({ video: 4_000_000, audio: 128_000 });
    expect(
      calculateReceivedBitrates(previous, [
        { id: "v", kind: "video", bytes: 0, timestamp: 2000 },
        { id: "other", kind: "audio", bytes: 16100, timestamp: 2000 },
      ]),
    ).toEqual({ video: null, audio: null });
    expect(calculateReceivedBitrates(previous, [{ id: "v", kind: "video", bytes: 101000, timestamp: 1500 }])).toEqual({
      video: 1_600_000,
      audio: null,
    });
    expect(
      calculateReceivedBitrates(previous, [
        { id: "v", kind: "video", bytes: 1000, timestamp: 1000 },
        { id: "a", kind: "audio", bytes: 100, timestamp: 2000 },
      ]),
    ).toEqual({ video: null, audio: 0 });
  });

  it("validates dialog state and tags input with the displayed view", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    channel.onmessage?.({ data: '{"type":"dialog","view":2,"status":"image","image":"YQ=="}' });
    expect(callbacks.onDialog).toHaveBeenCalledWith({ view: 2, status: "image", image: "YQ==" });
    connection.sendInput({ action: "click", x: 0.5, y: 0.5 }, 2);
    expect(channel.send).toHaveBeenCalledWith('{"action":"click","x":0.5,"y":0.5,"view":2}');
    channel.onmessage?.({ data: '{"type":"dialog","view":2,"status":"image","image":"<invalid>"}' });
    expect(callbacks.onError).toHaveBeenCalledOnce();
    expect(channel.close).toHaveBeenCalledOnce();
  });

  it("reports the game's menu bar and opens its menus with a dedicated input", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    const menuBar = [
      { label: "ファイル(F)", enabled: true },
      { label: "", enabled: false },
    ];
    channel.onmessage?.({
      data: JSON.stringify({ type: "dialog", view: 1, status: "game", image: null, menu: false, menuBar }),
    });
    expect(callbacks.onDialog).toHaveBeenLastCalledWith({ view: 1, status: "game", image: null, menuBar });
    channel.onmessage?.({
      data: '{"type":"dialog","view":1,"status":"game","image":null,"menu":false,"menuBar":[]}',
    });
    expect(callbacks.onDialog).toHaveBeenLastCalledWith({ view: 1, status: "game", image: null });
    connection.sendInput({ action: "openmenu", index: 0 }, 1);
    expect(channel.send).toHaveBeenCalledWith('{"action":"openmenu","index":0,"view":1}');
    channel.onmessage?.({ data: '{"ok":true,"error":null,"action":"openmenu"}' });
    expect(callbacks.onInputResult).toHaveBeenCalledWith({ ok: true, error: null, action: "openmenu" });
    expect(callbacks.onError).not.toHaveBeenCalled();
    channel.onmessage?.({
      data: '{"type":"dialog","view":1,"status":"game","image":null,"menuBar":[{"label":1,"enabled":true}]}',
    });
    expect(callbacks.onError).toHaveBeenCalledOnce();
  });

  it("reports open game menus and closes them with a dedicated input", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    channel.onmessage?.({ data: '{"type":"dialog","view":4,"status":"image","image":"YQ==","menu":true}' });
    expect(callbacks.onDialog).toHaveBeenCalledWith({ view: 4, status: "image", image: "YQ==", menu: true });
    channel.onmessage?.({ data: '{"type":"dialog","view":5,"status":"game","image":null,"menu":false}' });
    expect(callbacks.onDialog).toHaveBeenLastCalledWith({ view: 5, status: "game", image: null });
    connection.sendInput({ action: "closemenu" }, 4);
    expect(channel.send).toHaveBeenCalledWith('{"action":"closemenu","view":4}');
    channel.onmessage?.({ data: '{"ok":true,"error":null,"action":"closemenu"}' });
    expect(callbacks.onInputResult).toHaveBeenCalledWith({ ok: true, error: null, action: "closemenu" });
    expect(callbacks.onError).not.toHaveBeenCalled();
    channel.onmessage?.({ data: '{"type":"dialog","view":6,"status":"image","image":"YQ==","menu":"yes"}' });
    expect(callbacks.onError).toHaveBeenCalledOnce();
  });

  it("allows a viewer to request control and rejects input until control is granted", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const channel = new FakeChannel();
    socket.receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onopen?.();
    channel.onmessage?.({ data: '{"type":"control","owned":false}' });
    expect(() => connection.sendInput({ action: "up" })).toThrow();
    connection.takeControl();
    expect(channel.send).toHaveBeenCalledWith('{"action":"take_control"}');
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    connection.sendInput({ action: "up" });
    channel.onmessage?.({ data: '{"type":"control","owned":false}' });
    expect(() => connection.sendInput({ action: "up" })).toThrow();
    connection.close();
  });

  it("reports a minimized window and requests a restore only with control", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"dialog","view":3,"status":"minimized","image":null}' });
    expect(callbacks.onDialog).toHaveBeenCalledWith({ view: 3, status: "minimized", image: null });
    expect(() => connection.restoreWindow()).toThrow();
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    connection.restoreWindow();
    expect(channel.send).toHaveBeenCalledWith('{"action":"restore"}');
    channel.onmessage?.({ data: '{"ok":false,"error":"restore_failed","action":"restore"}' });
    expect(callbacks.onInputResult).toHaveBeenCalledWith({ ok: false, error: "restore_failed", action: "restore" });
    expect(callbacks.onError).not.toHaveBeenCalled();
    connection.close();
  });

  it("sets the stream volume only with control", async () => {
    const connection = connectRemote(events());
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    expect(() => connection.setStreamVolume(200)).toThrow();
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    connection.setStreamVolume(200);
    expect(channel.send).toHaveBeenCalledWith('{"action":"stream_volume","percent":200}');
    connection.close();
  });

  it("reports the action associated with each successful input", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    connection.sendInput({ action: "click", x: 0.5, y: 0.5 });
    channel.onmessage?.({ data: '{"ok":true,"error":null,"action":"click"}' });
    connection.sendInput({ action: "up" });
    channel.onmessage?.({ data: '{"ok":true,"error":null,"action":"up"}' });
    expect(callbacks.onInputResult).toHaveBeenNthCalledWith(1, { ok: true, error: null, action: "click" });
    expect(callbacks.onInputResult).toHaveBeenNthCalledWith(2, { ok: true, error: null, action: "up" });
    connection.close();
  });

  it("rejects a successful input response without a recognized action", async () => {
    const callbacks = events();
    connectRemote(callbacks);
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"ok":true,"error":null}' });
    expect(callbacks.onInputResult).not.toHaveBeenCalled();
    expect(callbacks.onError).toHaveBeenCalledOnce();
    expect(channel.close).toHaveBeenCalledOnce();
  });

  it("reports a stream switch rather than a connection error", async () => {
    const callbacks = events();
    connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    socket.receive({ type: "primulaSession", token: "secret", streamId: "1" });
    socket.receive({ type: "primulaStreamEnded", reason: "switched" });
    await flush();
    expect(callbacks.onStreamIdentity).toHaveBeenCalledWith("1");
    expect(callbacks.onStreamSwitched).toHaveBeenCalledOnce();
    expect(callbacks.onError).not.toHaveBeenCalled();
    expect(socket.close).toHaveBeenCalledOnce();
  });

  it("serializes early signalling and negotiates exactly one producer", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const peer = FakePeer.instances[0];
    expect(socket.url.href).toBe("wss://host.example.ts.net/ws");
    socket.receive({ type: "welcome", peerId: "consumer" });
    socket.receive({ type: "list", producers: [] });
    socket.receive({ type: "peerStatusChanged", roles: ["producer"] });
    socket.receive({ type: "list", producers: [{ id: "producer" }] });
    socket.receive({ type: "list", producers: [{ id: "producer" }] });
    peer.onicecandidate?.({ candidate: { toJSON: () => ({ candidate: "local", sdpMLineIndex: 0 }) } });
    socket.receive({ type: "peer", sessionId: "session", ice: { candidate: "remote", sdpMLineIndex: 0 } });
    socket.receive({ type: "peer", sessionId: "session", sdp: { type: "offer", sdp: "offer" } });
    socket.receive({ type: "sessionStarted", peerId: "producer", sessionId: "session" });
    socket.receive({ type: "peer", sessionId: "session", ice: { candidate: "", sdpMLineIndex: 0 } });
    await flush();
    expect(socket.sent).toEqual([
      { type: "setPeerStatus", roles: ["listener"], meta: null },
      { type: "list" },
      { type: "list" },
      { type: "startSession", peerId: "producer" },
      { type: "peer", sessionId: "session", ice: { candidate: "local", sdpMLineIndex: 0 } },
      { type: "peer", sessionId: "session", sdp: { type: "answer", sdp: "answer" } },
    ]);
    expect(peer.addIceCandidate).toHaveBeenCalledWith({ candidate: "remote", sdpMLineIndex: 0 });
    expect(peer.addIceCandidate).toHaveBeenCalledWith({ candidate: "", sdpMLineIndex: 0 });
    peer.onicecandidate?.({ candidate: { toJSON: () => ({ candidate: "", sdpMLineIndex: 0 }) } });
    expect(socket.sent).toContainEqual({
      type: "peer",
      sessionId: "session",
      ice: { candidate: "", sdpMLineIndex: 0 },
    });
    expect(callbacks.onError).not.toHaveBeenCalled();
    connection.close();
  });

  it("closes the peer and input channel when signalling is lost", async () => {
    const callbacks = events();
    const connection = connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const peer = FakePeer.instances[0];
    const channel = new FakeChannel();
    socket.receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    peer.ondatachannel?.({ channel });
    channel.onopen?.();
    expect(channel.send).toHaveBeenCalledWith('{"action":"identify","token":"secret"}');
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    connection.sendInput({ action: "up" });
    expect(channel.send).toHaveBeenCalledWith('{"action":"up","view":0}');
    channel.onmessage?.({ data: '{"ok":false,"error":"Not focused"}' });
    expect(callbacks.onInputResult).toHaveBeenCalledWith({ ok: false, error: "Not focused" });

    socket.onclose?.();
    expect(peer.close).toHaveBeenCalledOnce();
    expect(channel.close).toHaveBeenCalledOnce();
    expect(callbacks.onInputState).toHaveBeenLastCalledWith(false);
    expect(callbacks.onError).toHaveBeenCalledOnce();
    expect(() => connection.sendInput({ action: "up" })).toThrow("not available");
    channel.onmessage?.({ data: '{"ok":true}' });
    expect(callbacks.onInputResult).toHaveBeenCalledOnce();
    socket.onerror?.();
    connection.close();
    expect(peer.close).toHaveBeenCalledOnce();
    expect(callbacks.onError).toHaveBeenCalledOnce();
  });

  it("does not send an answer if signalling closes during negotiation", async () => {
    const callbacks = events();
    connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const peer = FakePeer.instances[0];
    let finish!: () => void;
    peer.setRemoteDescription.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    socket.receive({ type: "welcome", peerId: "consumer" });
    socket.receive({ type: "list", producers: [{ id: "producer" }] });
    socket.receive({ type: "sessionStarted", peerId: "producer", sessionId: "session" });
    socket.receive({ type: "peer", sessionId: "session", sdp: { type: "offer", sdp: "offer" } });
    await flush();
    expect(peer.setRemoteDescription).toHaveBeenCalledOnce();
    socket.onclose?.();
    finish();
    await flush();
    expect(peer.createAnswer).not.toHaveBeenCalled();
    expect(socket.sent).not.toContainEqual(expect.objectContaining({ sdp: expect.anything() }));
  });

  it("rejects malformed or unexpected signalling and closes the connection", async () => {
    const callbacks = events();
    connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const peer = FakePeer.instances[0];
    socket.receive({ type: "sessionStarted", peerId: "other", sessionId: "session" });
    await flush();
    expect(peer.close).toHaveBeenCalledOnce();
    expect(socket.close).toHaveBeenCalledOnce();
    expect(callbacks.onError).toHaveBeenCalledOnce();
  });

  it("closes on an end-session message for the active session", async () => {
    const callbacks = events();
    connectRemote(callbacks);
    const socket = FakeSocket.instances[0];
    const peer = FakePeer.instances[0];
    socket.receive({ type: "welcome", peerId: "consumer" });
    socket.receive({ type: "list", producers: [{ id: "producer" }] });
    socket.receive({ type: "sessionStarted", peerId: "producer", sessionId: "session" });
    socket.receive({ type: "endSession", sessionId: "session" });
    await flush();
    expect(peer.close).toHaveBeenCalledOnce();
    expect(callbacks.onError).toHaveBeenCalledWith(expect.objectContaining({ message: "Remote session ended" }));
  });

  it("rejects invalid input responses", () => {
    const callbacks = events();
    connectRemote(callbacks);
    const peer = FakePeer.instances[0];
    const channel = new FakeChannel();
    peer.ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"ok":"yes"}' });
    expect(peer.close).toHaveBeenCalledOnce();
    expect(callbacks.onError).toHaveBeenCalledOnce();
    expect(callbacks.onInputResult).not.toHaveBeenCalled();
  });

  it("rejects input when the channel has too much buffered data", async () => {
    const connection = connectRemote(events());
    const channel = new FakeChannel();
    FakeSocket.instances[0].receive({ type: "primulaSession", token: "secret", streamId: "1" });
    await flush();
    FakePeer.instances[0].ondatachannel?.({ channel });
    channel.onmessage?.({ data: '{"type":"control","owned":true}' });
    channel.send.mockClear();
    channel.bufferedAmount = 256 * 1024;
    expect(() => connection.sendInput({ action: "up" })).toThrow("congested");
    expect(channel.send).not.toHaveBeenCalled();
    connection.close();
  });

  it("refuses an insecure page origin", () => {
    vi.stubGlobal("window", { location: { href: "http://localhost/" } });
    expect(() => connectRemote(events())).toThrow("requires HTTPS");
    expect(FakePeer.instances).toHaveLength(0);
  });
});
