export type RemoteInput =
  | { action: "click" | "right" | "down" | "move"; x: number; y: number }
  | { action: "scroll"; x: number; y: number; delta: number }
  | { action: "up" }
  | { action: "text"; text: string }
  | { action: "key"; key: RemoteEditKey }
  | { action: "closemenu" }
  | { action: "openmenu"; index: number };

export type RemoteEditKey = "backspace" | "delete" | "left" | "right" | "up" | "down";

export type RemoteDialog = {
  view: number;
  status: "game" | "pending" | "image" | "minimized" | "unavailable";
  image: string | null;
  /** Whether the view shows the game's open popup menus instead of a dialog. */
  menu?: boolean;
  /** The game window's menu bar, which the stream does not show. */
  menuBar?: RemoteMenuBarItem[];
};
export type RemoteMenuBarItem = { label: string; enabled: boolean };

function isMenuBar(value: unknown): value is RemoteMenuBarItem[] {
  return (
    Array.isArray(value) &&
    value.length <= 32 &&
    value.every(
      (item) =>
        isRecord(item) &&
        Object.keys(item).length === 2 &&
        typeof item.label === "string" &&
        [...item.label].length <= 64 &&
        typeof item.enabled === "boolean",
    )
  );
}
export type ReceivedMediaSample = { id: string; kind: "audio" | "video"; bytes: number; timestamp: number };
export type ReceivedBitrates = { audio: number | null; video: number | null };
/** Totals since the connection opened, or null where the browser does not report them. */
export type ReceivedVideoCounters = {
  packetsLost: number | null;
  nackCount: number | null;
  pliCount: number | null;
  freezeCount: number | null;
  framesDropped: number | null;
};
export type ReceivedStats = {
  samples: ReceivedMediaSample[];
  remoteAddress: string | null;
  /** Null when no video is received. */
  video: ReceivedVideoCounters | null;
};

const VIDEO_COUNTERS = ["packetsLost", "nackCount", "pliCount", "freezeCount", "framesDropped"] as const;

export interface RemoteConnectionEvents {
  onTrack: (track: MediaStreamTrack) => void;
  onConnectionState: (state: RTCPeerConnectionState) => void;
  onInputState: (available: boolean) => void;
  onControlChannel: (available: boolean) => void;
  onInputResult: (result: { ok: boolean; error: string | null; action?: RemoteInput["action"] | "restore" }) => void;
  onDialog: (dialog: RemoteDialog) => void;
  onStreamIdentity: (id: string) => void;
  onStreamSwitched: () => void;
  onError: (error: Error) => void;
}

export interface RemoteConnection {
  sendInput: (input: RemoteInput, view?: number) => void;
  takeControl: () => void;
  restoreWindow: () => void;
  /** Sets how loud the stream's audio is for every viewer, which only the device with control may do. */
  setStreamVolume: (percent: number) => void;
  getReceivedStats: () => Promise<ReceivedStats>;
  close: () => void;
}

const MAX_INPUT_BUFFERED_BYTES = 256 * 1024;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function requiredString(value: unknown): string {
  if (typeof value !== "string" || value.length === 0) {
    throw new Error("Invalid signalling message");
  }
  return value;
}

export function calculateReceivedBitrates(
  previous: ReceivedMediaSample[],
  current: ReceivedMediaSample[],
): ReceivedBitrates {
  function rate(kind: "audio" | "video"): number | null {
    const before = previous.filter((item) => item.kind === kind);
    const after = current.filter((item) => item.kind === kind);
    if (!after.length || before.length !== after.length) return null;
    let total = 0;
    for (const sample of after) {
      const old = before.find((item) => item.id === sample.id);
      if (!old || sample.bytes < old.bytes || sample.timestamp <= old.timestamp) return null;
      total += ((sample.bytes - old.bytes) * 8000) / (sample.timestamp - old.timestamp);
    }
    return total;
  }
  return { audio: rate("audio"), video: rate("video") };
}

export function connectRemote(events: RemoteConnectionEvents): RemoteConnection {
  const url = new URL("/ws", window.location.href);
  if (url.protocol !== "https:") {
    throw new Error("Remote connection requires HTTPS");
  }
  url.protocol = "wss:";
  const peer = new RTCPeerConnection({ iceServers: [] });
  let socket: WebSocket;
  try {
    socket = new WebSocket(url, "primula-v1");
  } catch (error) {
    peer.close();
    throw error;
  }

  let closed = false;
  let welcomed = false;
  let requestedProducer: string | undefined;
  let sessionId: string | undefined;
  let channel: RTCDataChannel | undefined;
  let token: string | undefined;
  let identified = false;
  let inputOwned = false;
  let processing = Promise.resolve();
  const pendingMessages: Record<string, unknown>[] = [];
  const localCandidates: RTCIceCandidateInit[] = [];
  const remoteCandidates: RTCIceCandidateInit[] = [];

  function close() {
    if (closed) return;
    closed = true;
    if (channel) {
      channel.close();
      channel = undefined;
      events.onInputState(false);
      events.onControlChannel(false);
    }
    peer.close();
    socket.close();
    events.onConnectionState("closed");
  }

  function fail(error: unknown) {
    if (closed) return;
    close();
    events.onError(error instanceof Error ? error : new Error(String(error)));
  }

  function send(message: object) {
    if (closed || socket.readyState !== WebSocket.OPEN) {
      throw new Error("Signalling connection is not open");
    }
    socket.send(JSON.stringify(message));
  }

  async function handlePeer(message: Record<string, unknown>) {
    const id = requiredString(message.sessionId);
    if (!sessionId) {
      if (pendingMessages.length >= 128) throw new Error("Too many pending signalling messages");
      pendingMessages.push(message);
      return;
    }
    if (id !== sessionId) throw new Error("Unexpected signalling session");
    if (isRecord(message.sdp)) {
      if (message.sdp.type !== "offer") throw new Error("Expected a WebRTC offer");
      await peer.setRemoteDescription({ type: "offer", sdp: requiredString(message.sdp.sdp) });
      if (closed) return;
      for (const candidate of remoteCandidates.splice(0)) {
        await peer.addIceCandidate(candidate);
        if (closed) return;
      }
      const answer = await peer.createAnswer();
      if (closed) return;
      await peer.setLocalDescription(answer);
      if (closed) return;
      const local = peer.localDescription;
      if (!local || local.type !== "answer" || !local.sdp) {
        throw new Error("WebRTC answer is unavailable");
      }
      send({ type: "peer", sessionId, sdp: { type: "answer", sdp: local.sdp } });
    } else if (isRecord(message.ice)) {
      const candidate = message.ice.candidate;
      const index = message.ice.sdpMLineIndex;
      if (typeof candidate !== "string" || typeof index !== "number" || !Number.isInteger(index) || index < 0) {
        throw new Error("Invalid ICE candidate");
      }
      const ice = { candidate, sdpMLineIndex: index };
      if (peer.remoteDescription) {
        await peer.addIceCandidate(ice);
      } else {
        if (remoteCandidates.length >= 128) throw new Error("Too many ICE candidates");
        remoteCandidates.push(ice);
      }
    } else {
      throw new Error("Invalid peer message");
    }
  }

  async function handleMessage(data: unknown) {
    if (typeof data !== "string") throw new Error("Invalid signalling frame");
    const message: unknown = JSON.parse(data);
    if (!isRecord(message)) throw new Error("Invalid signalling message");
    switch (message.type) {
      case "primulaSession":
        if (token) throw new Error("Duplicate remote session identity");
        token = requiredString(message.token);
        events.onStreamIdentity(requiredString(message.streamId));
        identifyChannel();
        break;
      case "primulaStreamEnded":
        if (message.reason === "switched") {
          events.onStreamSwitched();
          close();
        }
        break;
      case "welcome":
        if (welcomed) throw new Error("Duplicate signalling welcome");
        welcomed = true;
        send({ type: "setPeerStatus", roles: ["listener"], meta: null });
        send({ type: "list" });
        break;
      case "peerStatusChanged":
        if (!Array.isArray(message.roles)) throw new Error("Invalid peer status");
        if (welcomed && !requestedProducer && message.roles.includes("producer")) {
          send({ type: "list" });
        }
        break;
      case "list": {
        if (!welcomed || !Array.isArray(message.producers)) throw new Error("Invalid producer list");
        if (!requestedProducer && message.producers.length > 0) {
          const producer = message.producers[0];
          if (!isRecord(producer)) throw new Error("Invalid producer");
          requestedProducer = requiredString(producer.id);
          send({ type: "startSession", peerId: requestedProducer });
        }
        break;
      }
      case "sessionStarted":
        if (!requestedProducer || sessionId || message.peerId !== requestedProducer) {
          throw new Error("Unexpected signalling session");
        }
        sessionId = requiredString(message.sessionId);
        for (const ice of localCandidates.splice(0)) send({ type: "peer", sessionId, ice });
        for (const pending of pendingMessages.splice(0)) {
          await handlePeer(pending);
          if (closed) return;
        }
        break;
      case "peer":
        await handlePeer(message);
        break;
      case "endSession":
        if (requiredString(message.sessionId) !== sessionId) {
          throw new Error("Unexpected signalling session");
        }
        throw new Error("Remote session ended");
      case "error":
        throw new Error(requiredString(message.details));
      default:
        throw new Error("Unknown signalling message");
    }
  }

  socket.onmessage = (event) => {
    processing = processing
      .then(async () => {
        if (!closed) await handleMessage(event.data);
      })
      .catch(fail);
  };
  function identifyChannel() {
    if (!closed && token && channel?.readyState === "open" && !identified) {
      channel.send(JSON.stringify({ action: "identify", token }));
      identified = true;
      events.onControlChannel(true);
    }
  }
  socket.onerror = () => fail(new Error("Signalling connection failed"));
  socket.onclose = () => fail(new Error("Signalling connection closed"));
  peer.ontrack = (event) => {
    if (!closed) events.onTrack(event.track);
  };
  peer.onconnectionstatechange = () => {
    if (closed) return;
    events.onConnectionState(peer.connectionState);
    if (peer.connectionState === "failed" || peer.connectionState === "closed") {
      fail(new Error(`WebRTC connection ${peer.connectionState}`));
    }
  };
  peer.onicecandidate = (event) => {
    if (closed || !event.candidate) return;
    const candidate = event.candidate.toJSON();
    if (typeof candidate.candidate !== "string" || candidate.sdpMLineIndex == null) {
      fail(new Error("Invalid local ICE candidate"));
      return;
    }
    const ice = { candidate: candidate.candidate, sdpMLineIndex: candidate.sdpMLineIndex };
    try {
      if (sessionId) send({ type: "peer", sessionId, ice });
      else if (localCandidates.length < 128) localCandidates.push(ice);
      else throw new Error("Too many ICE candidates");
    } catch (error) {
      fail(error);
    }
  };
  peer.ondatachannel = (event) => {
    if (closed || channel || event.channel.label !== "primula-input") {
      event.channel.close();
      return;
    }
    const incoming = event.channel;
    channel = incoming;
    incoming.onopen = identifyChannel;
    incoming.onclose = () => {
      if (!closed && channel === incoming) {
        channel = undefined;
        inputOwned = false;
        events.onInputState(false);
        events.onControlChannel(false);
      }
    };
    incoming.onerror = () => {
      if (channel === incoming) fail(new Error("Input channel failed"));
    };
    incoming.onmessage = (message) => {
      if (closed || channel !== incoming) return;
      try {
        if (typeof message.data !== "string") throw new Error("Invalid input response");
        const result: unknown = JSON.parse(message.data);
        if (isRecord(result) && result.type === "control" && typeof result.owned === "boolean") {
          inputOwned = result.owned;
          events.onInputState(result.owned);
          return;
        }
        if (isRecord(result) && result.type === "dialog") {
          const image = result.image;
          if (
            !Number.isSafeInteger(result.view) ||
            typeof result.view !== "number" ||
            result.view < 0 ||
            (result.status !== "game" &&
              result.status !== "pending" &&
              result.status !== "image" &&
              result.status !== "minimized" &&
              result.status !== "unavailable") ||
            (result.status === "image"
              ? typeof image !== "string" || image.length > 60000 || !/^[A-Za-z0-9+/]+={0,2}$/.test(image)
              : image !== null) ||
            (typeof image !== "string" && image !== null) ||
            (result.menu !== undefined && typeof result.menu !== "boolean") ||
            (result.menuBar !== undefined && !isMenuBar(result.menuBar))
          ) {
            throw new Error("Invalid dialog state");
          }
          events.onDialog({
            view: result.view,
            status: result.status,
            image,
            ...(result.menu === true ? { menu: true } : {}),
            ...(isMenuBar(result.menuBar) && result.menuBar.length ? { menuBar: result.menuBar } : {}),
          });
          return;
        }
        if (
          !isRecord(result) ||
          typeof result.ok !== "boolean" ||
          (result.error != null && typeof result.error !== "string") ||
          (result.action !== undefined &&
            result.action !== "click" &&
            result.action !== "right" &&
            result.action !== "down" &&
            result.action !== "move" &&
            result.action !== "scroll" &&
            result.action !== "up" &&
            result.action !== "text" &&
            result.action !== "key" &&
            result.action !== "closemenu" &&
            result.action !== "openmenu" &&
            result.action !== "restore") ||
          (result.ok && result.action === undefined)
        ) {
          throw new Error("Invalid input response");
        }
        events.onInputResult({
          ok: result.ok,
          error: result.error ?? null,
          ...(result.action === undefined ? {} : { action: result.action }),
        });
      } catch (error) {
        fail(error);
      }
    };
    if (incoming.readyState === "open") identifyChannel();
  };

  return {
    sendInput(input, view = 0) {
      if (closed || !channel || channel.readyState !== "open" || !inputOwned) {
        throw new Error("Input channel is not available");
      }
      if (channel.bufferedAmount >= MAX_INPUT_BUFFERED_BYTES) {
        throw new Error("Input channel is congested");
      }
      channel.send(JSON.stringify({ ...input, view }));
    },
    takeControl() {
      if (closed || !channel || channel.readyState !== "open" || !identified) {
        throw new Error("Input channel is not available");
      }
      if (channel.bufferedAmount >= MAX_INPUT_BUFFERED_BYTES) throw new Error("Input channel is congested");
      channel.send(JSON.stringify({ action: "take_control" }));
    },
    restoreWindow() {
      if (closed || !channel || channel.readyState !== "open" || !inputOwned) {
        throw new Error("Input channel is not available");
      }
      if (channel.bufferedAmount >= MAX_INPUT_BUFFERED_BYTES) throw new Error("Input channel is congested");
      channel.send(JSON.stringify({ action: "restore" }));
    },
    setStreamVolume(percent) {
      if (closed || !channel || channel.readyState !== "open" || !inputOwned) {
        throw new Error("Input channel is not available");
      }
      if (channel.bufferedAmount >= MAX_INPUT_BUFFERED_BYTES) throw new Error("Input channel is congested");
      channel.send(JSON.stringify({ action: "stream_volume", percent }));
    },
    async getReceivedStats() {
      const report = await peer.getStats();
      const samples: ReceivedMediaSample[] = [];
      let video: ReceivedVideoCounters | null = null;
      const selectedPairs = new Set<string>();
      report.forEach((value: unknown) => {
        if (!isRecord(value)) return;
        if (
          value.type === "transport" &&
          typeof value.selectedCandidatePairId === "string" &&
          value.selectedCandidatePairId
        ) {
          selectedPairs.add(value.selectedCandidatePairId);
        }
        if (value.type !== "inbound-rtp") return;
        const kind = value.kind ?? value.mediaType;
        if (kind === "video") {
          const counters = video ?? {
            packetsLost: null,
            nackCount: null,
            pliCount: null,
            freezeCount: null,
            framesDropped: null,
          };
          for (const name of VIDEO_COUNTERS) {
            const count = value[name];
            if (typeof count === "number" && Number.isFinite(count)) counters[name] = (counters[name] ?? 0) + count;
          }
          video = counters;
        }
        if (
          (kind !== "audio" && kind !== "video") ||
          typeof value.id !== "string" ||
          typeof value.bytesReceived !== "number" ||
          !Number.isFinite(value.bytesReceived) ||
          value.bytesReceived < 0 ||
          typeof value.timestamp !== "number" ||
          !Number.isFinite(value.timestamp)
        )
          return;
        samples.push({ id: value.id, kind, bytes: value.bytesReceived, timestamp: value.timestamp });
      });
      let remoteAddress: string | null = null;
      if (selectedPairs.size === 1) {
        const pair: unknown = report.get([...selectedPairs][0]);
        if (isRecord(pair) && pair.type === "candidate-pair" && typeof pair.remoteCandidateId === "string") {
          const remote: unknown = report.get(pair.remoteCandidateId);
          if (isRecord(remote) && remote.type === "remote-candidate") {
            const address = remote.address ?? remote.ip;
            if (typeof address === "string" && address.trim()) remoteAddress = address;
          }
        }
      }
      return { samples, remoteAddress, video };
    },
    close,
  };
}
