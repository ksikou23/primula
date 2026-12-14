//! The parts of the remote that do not stream: the web server, pairing, passkeys, the audit log
//! and the signalling relay. They build without GStreamer.

pub mod audit;
pub mod client_requests;
mod hub;
pub mod pairing;
mod peer_events;
mod peers;
pub mod remote_server;
pub mod signalling;
pub mod signalling_proxy;
pub mod tailscale;
pub mod unlock;
pub mod webauthn;

/// The version of what PCs send each other: the requests a hub sends to the PCs whose games it
/// shows. Raise it whenever a change would make PCs on different versions misunderstand each other.
pub const PROTOCOL_VERSION: u32 = 1;
/// The request header that carries `PROTOCOL_VERSION`.
pub const PROTOCOL_HEADER: &str = "primula-protocol";
