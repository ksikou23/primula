const PEER_ERRORS = [
  "peer_invalid_origin",
  "peer_is_self",
  "peer_unreachable",
  "peer_rejected",
  "peer_protocol_mismatch",
  "peer_unavailable",
  "peer_invalid_response",
] as const;

/** Failures in reaching the relay this PC manages. */
const RELAY_ERRORS = [
  "relay_unreachable",
  "relay_rejected",
  "relay_protocol_mismatch",
  "relay_unavailable",
  "relay_not_relay",
  "relay_invalid_response",
  "relay_pairing_failed",
  "relay_not_managed",
] as const;

export function remoteErrorKey(
  error: string,
):
  | "remoteAdmin.missingRuntime"
  | "remoteAdmin.invalidGstreamerPath"
  | `remoteAdmin.peerError.${(typeof PEER_ERRORS)[number]}`
  | `relayAdmin.errors.${(typeof RELAY_ERRORS)[number]}`
  | null {
  if ((PEER_ERRORS as readonly string[]).includes(error))
    return `remoteAdmin.peerError.${error as (typeof PEER_ERRORS)[number]}`;
  if ((RELAY_ERRORS as readonly string[]).includes(error))
    return `relayAdmin.errors.${error as (typeof RELAY_ERRORS)[number]}`;
  switch (error) {
    case "remote_dependency_missing":
      return "remoteAdmin.missingRuntime";
    case "remote_gstreamer_path_invalid":
      return "remoteAdmin.invalidGstreamerPath";
    default:
      return null;
  }
}
