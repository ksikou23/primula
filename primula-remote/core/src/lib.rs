//! The parts of the remote that do not stream: the web server, pairing, passkeys, the audit log
//! and the signalling relay. They build without GStreamer.

pub mod audit;
pub mod client_requests;
pub mod pairing;
pub mod remote_server;
pub mod signalling;
pub mod signalling_proxy;
pub mod tailscale;
pub mod unlock;
pub mod webauthn;
