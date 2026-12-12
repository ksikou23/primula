use crate::unlock::{BACKGROUND_LOCK_CHOICES, DEFAULT_BACKGROUND_LOCK, UnlockMethod};
use ring::digest::{SHA256, digest};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fmt,
    io::{self, BufRead, IsTerminal, Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub(crate) const PIN_LIFETIME: Duration = Duration::from_secs(300);
/// A ticket is opened by Primula on this PC right after it is issued, so it is short lived.
pub(crate) const TICKET_LIFETIME: Duration = Duration::from_secs(60);
const MAX_ATTEMPTS: u8 = 5;
const MAX_MESSAGE_BYTES: u64 = 65_536;

struct PendingPairing {
    pin: String,
    kind: DeviceKind,
    expires: Instant,
    failures: u8,
}

/// A one-time credential with which Primula pairs a window or a browser on this PC, without a PIN
/// for the user to enter.
struct PendingTicket {
    ticket: String,
    expires: Instant,
}

pub(crate) struct Pairing {
    db: Connection,
    pending: Option<PendingPairing>,
    ticket: Option<PendingTicket>,
}

/// What a paired device is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// A phone or another device that a person uses the remote from, with a cookie.
    #[default]
    Device,
    /// A PC that shows this PC's games among its own, sending its credential with each request.
    Hub,
    /// A PC that manages a relay, sending its credential with each request.
    Admin,
}

impl DeviceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Hub => "hub",
            Self::Admin => "admin",
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Device {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: DeviceKind,
    /// The stable ID of the Tailscale node the credential is bound to, once the device has
    /// connected through Tailscale Serve.
    #[serde(skip)]
    pub(crate) node_id: Option<String>,
    pub(crate) unlock: UnlockMethod,
    /// How long the device may stay in the background before it locks; see
    /// `BACKGROUND_LOCK_CHOICES`.
    pub(crate) background_lock_seconds: u32,
}

const DEVICE_COLUMNS: &str = "id, name, node_id, unlock, background_lock, kind";

/// Reads a device from a row of `DEVICE_COLUMNS`.
fn device_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Device> {
    let unlock: String = row.get(3)?;
    let background_lock: i64 = row.get(4)?;
    let kind: String = row.get(5)?;
    Ok(Device {
        id: row.get(0)?,
        name: row.get(1)?,
        // An unknown kind is treated as a device, which has the fewest permissions.
        kind: [DeviceKind::Hub, DeviceKind::Admin]
            .into_iter()
            .find(|known| known.as_str() == kind)
            .unwrap_or(DeviceKind::Device),
        node_id: row.get(2)?,
        // An unknown method still locks the device.
        unlock: UnlockMethod::parse(&unlock).unwrap_or(UnlockMethod::Passkey),
        // An unknown time locks on every return.
        background_lock_seconds: u32::try_from(background_lock)
            .ok()
            .filter(|seconds| BACKGROUND_LOCK_CHOICES.contains(seconds))
            .unwrap_or(0),
    })
}

/// Why pairing was refused, as a code recorded in the audit log.
#[derive(Debug)]
pub(crate) struct PairingRejected(pub(crate) &'static str);

impl fmt::Display for PairingRejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Error for PairingRejected {}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Begin {},
    Pair { pin: String, name: String },
    Authenticate { token: String },
    List {},
    Revoke { id: String },
}

pub(crate) fn random_hex(size: usize) -> Result<String, Box<dyn Error>> {
    let mut bytes = vec![0; size];
    getrandom::fill(&mut bytes).map_err(|error| format!("Random generation failed: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn random_pin() -> Result<String, Box<dyn Error>> {
    const COUNT: u32 = 1_000_000;
    const LIMIT: u32 = u32::MAX - u32::MAX % COUNT;
    loop {
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("Random generation failed: {error}"))?;
        let value = u32::from_ne_bytes(bytes);
        if value < LIMIT {
            return Ok(format!("{:06}", value % COUNT));
        }
    }
}

fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Pairing {
    pub(crate) fn new(db: Connection) -> Result<Self, Box<dyn Error>> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS paired_devices (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                credential_hash BLOB UNIQUE NOT NULL,
                node_id TEXT,
                unlock TEXT NOT NULL DEFAULT 'none',
                background_lock INTEGER NOT NULL DEFAULT 120,
                kind TEXT NOT NULL DEFAULT 'device'
            ) STRICT;",
        )?;
        // Columns added after devices may already have been paired.
        for (column, definition) in [
            ("node_id", "node_id TEXT"),
            ("unlock", "unlock TEXT NOT NULL DEFAULT 'none'"),
            (
                "background_lock",
                "background_lock INTEGER NOT NULL DEFAULT 120",
            ),
            ("kind", "kind TEXT NOT NULL DEFAULT 'device'"),
        ] {
            let exists = db
                .prepare("SELECT 1 FROM pragma_table_info('paired_devices') WHERE name = ?1")?
                .exists([column])?;
            if !exists {
                db.execute_batch(&format!(
                    "ALTER TABLE paired_devices ADD COLUMN {definition}"
                ))?;
            }
        }
        Ok(Self {
            db,
            pending: None,
            ticket: None,
        })
    }

    /// Issues a PIN that pairs one device of a kind.
    pub(crate) fn begin(
        &mut self,
        now: Instant,
        kind: DeviceKind,
    ) -> Result<String, Box<dyn Error>> {
        let pin = random_pin()?;
        self.pending = Some(PendingPairing {
            pin: pin.clone(),
            kind,
            expires: now + PIN_LIFETIME,
            failures: 0,
        });
        Ok(pin)
    }

    pub(crate) fn pair(
        &mut self,
        pin: &str,
        name: &str,
        kind: DeviceKind,
        now: Instant,
    ) -> Result<(Device, String), Box<dyn Error>> {
        let pending = self.pending.as_mut().ok_or(PairingRejected("not_active"))?;
        if now >= pending.expires {
            self.pending = None;
            return Err(PairingRejected("expired").into());
        }
        // A PIN for the other kind counts as incorrect, so that a phone cannot pair as a hub.
        let valid = pin.len() == pending.pin.len()
            && bool::from(pin.as_bytes().ct_eq(pending.pin.as_bytes()))
            && kind == pending.kind;
        if !valid {
            pending.failures += 1;
            if pending.failures >= MAX_ATTEMPTS {
                self.pending = None;
                return Err(PairingRejected("too_many_attempts").into());
            }
            return Err(PairingRejected("incorrect_pin").into());
        }
        let paired = self.add_device(name, kind)?;
        self.pending = None;
        Ok(paired)
    }

    /// Issues a ticket that pairs one device, replacing one not yet used.
    pub(crate) fn issue_ticket(&mut self, now: Instant) -> Result<String, Box<dyn Error>> {
        let ticket = random_hex(32)?;
        self.ticket = Some(PendingTicket {
            ticket: ticket.clone(),
            expires: now + TICKET_LIFETIME,
        });
        Ok(ticket)
    }

    /// Pairs a device on this PC with a ticket, which is used up by any attempt: one from another
    /// PC means the ticket has leaked.
    pub(crate) fn pair_with_ticket(
        &mut self,
        ticket: &str,
        name: &str,
        from_this_pc: bool,
        now: Instant,
    ) -> Result<(Device, String), Box<dyn Error>> {
        let pending = self.ticket.take().ok_or(PairingRejected("not_active"))?;
        if now >= pending.expires {
            return Err(PairingRejected("expired").into());
        }
        if !from_this_pc {
            return Err(PairingRejected("ticket_from_other_node").into());
        }
        let valid = ticket.len() == pending.ticket.len()
            && bool::from(ticket.as_bytes().ct_eq(pending.ticket.as_bytes()));
        if !valid {
            return Err(PairingRejected("incorrect_ticket").into());
        }
        self.add_device(name, DeviceKind::Device)
    }

    fn add_device(&self, name: &str, kind: DeviceKind) -> Result<(Device, String), Box<dyn Error>> {
        let name = name.trim();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err(PairingRejected("invalid_name").into());
        }
        let device = Device {
            id: random_hex(16)?,
            name: name.to_owned(),
            kind,
            node_id: None,
            unlock: UnlockMethod::None,
            background_lock_seconds: DEFAULT_BACKGROUND_LOCK,
        };
        let token = random_hex(32)?;
        let hash = digest(&SHA256, token.as_bytes());
        self.db.execute(
            "INSERT INTO paired_devices (id, name, credential_hash, kind) VALUES (?1, ?2, ?3, ?4)",
            params![device.id, device.name, hash.as_ref(), kind.as_str()],
        )?;
        Ok((device, token))
    }

    pub(crate) fn authenticate(&self, token: &str) -> Result<Option<Device>, Box<dyn Error>> {
        if !valid_hex(token, 64) {
            return Ok(None);
        }
        let hash = digest(&SHA256, token.as_bytes());
        Ok(self
            .db
            .query_row(
                &format!("SELECT {DEVICE_COLUMNS} FROM paired_devices WHERE credential_hash = ?1"),
                [hash.as_ref()],
                device_row,
            )
            .optional()?)
    }

    pub(crate) fn list(&self) -> Result<Vec<Device>, Box<dyn Error>> {
        let mut query = self.db.prepare(&format!(
            "SELECT {DEVICE_COLUMNS} FROM paired_devices ORDER BY name, id"
        ))?;
        let devices = query
            .query_map([], device_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(devices)
    }

    /// Binds a device that is not yet bound to a node. Returns whether it was bound.
    pub(crate) fn bind_node(&mut self, id: &str, node_id: &str) -> Result<bool, Box<dyn Error>> {
        Ok(self.db.execute(
            "UPDATE paired_devices SET node_id = ?2 WHERE id = ?1 AND node_id IS NULL",
            [id, node_id],
        )? == 1)
    }

    /// Sets what a device needs before it may use the remote. Returns whether the device exists.
    pub(crate) fn set_unlock(
        &mut self,
        id: &str,
        unlock: UnlockMethod,
    ) -> Result<bool, Box<dyn Error>> {
        Ok(self.db.execute(
            "UPDATE paired_devices SET unlock = ?2 WHERE id = ?1",
            [id, unlock.as_str()],
        )? == 1)
    }

    /// Sets how long a device may stay in the background before it locks. Returns whether the
    /// device exists.
    pub(crate) fn set_background_lock(
        &mut self,
        id: &str,
        seconds: u32,
    ) -> Result<bool, Box<dyn Error>> {
        if !BACKGROUND_LOCK_CHOICES.contains(&seconds) {
            return Err("Unsupported background lock time".into());
        }
        Ok(self.db.execute(
            "UPDATE paired_devices SET background_lock = ?2 WHERE id = ?1",
            params![id, seconds],
        )? == 1)
    }

    pub(crate) fn revoke(&mut self, id: &str) -> Result<bool, Box<dyn Error>> {
        if !valid_hex(id, 32) {
            return Err("Invalid device ID".into());
        }
        Ok(self
            .db
            .execute("DELETE FROM paired_devices WHERE id = ?1", [id])?
            == 1)
    }

    fn handle(&mut self, command: Command) -> Result<serde_json::Value, Box<dyn Error>> {
        match command {
            Command::Begin {} => Ok(serde_json::json!({
                "pin": self.begin(Instant::now(), DeviceKind::Device)?,
                "expires_in_seconds": PIN_LIFETIME.as_secs(),
            })),
            Command::Pair { pin, name } => {
                let (device, token) = self.pair(&pin, &name, DeviceKind::Device, Instant::now())?;
                Ok(serde_json::json!({ "device": device, "token": token }))
            }
            Command::Authenticate { token } => {
                let device = self.authenticate(&token)?.ok_or("Invalid credential")?;
                Ok(serde_json::json!({ "device": device }))
            }
            Command::List {} => Ok(serde_json::json!({ "devices": self.list()? })),
            Command::Revoke { id } => {
                if !self.revoke(&id)? {
                    return Err("Device not found".into());
                }
                Ok(serde_json::json!({}))
            }
        }
    }
}

pub fn run(path: &Path) -> Result<(), Box<dyn Error>> {
    if io::stdout().is_terminal() {
        return Err("Pairing diagnostics require a trusted parent process".into());
    }
    let mut pairing = Pairing::new(Connection::open(path)?)?;
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    loop {
        let mut line = Vec::new();
        let read = (&mut input)
            .take(MAX_MESSAGE_BYTES + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if read as u64 > MAX_MESSAGE_BYTES {
            return Err("Pairing command exceeds size limit".into());
        }
        let result = serde_json::from_slice::<Command>(&line)
            .map_err(|error| -> Box<dyn Error> { error.into() })
            .and_then(|command| pairing.handle(command));
        let response = match result {
            Ok(data) => serde_json::json!({ "ok": true, "data": data }),
            Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_pin_expires_and_is_invalidated_after_failed_attempts() {
        let mut pairing = Pairing::new(Connection::open_in_memory().unwrap()).unwrap();
        let now = Instant::now();
        let pin = pairing.begin(now, DeviceKind::Device).unwrap();
        assert_eq!(pin.len(), 6);
        assert!(pin.bytes().all(|byte| byte.is_ascii_digit()));
        assert!(
            pairing
                .pair(&pin, "phone", DeviceKind::Device, now + PIN_LIFETIME)
                .is_err()
        );
        let pin = pairing.begin(now, DeviceKind::Device).unwrap();
        for _ in 0..MAX_ATTEMPTS {
            assert!(
                pairing
                    .pair("incorrect", "phone", DeviceKind::Device, now)
                    .is_err()
            );
        }
        assert!(
            pairing
                .pair(&pin, "phone", DeviceKind::Device, now)
                .is_err()
        );
        let pin = pairing.begin(now, DeviceKind::Device).unwrap();
        assert!(pairing.pair(&pin, "phone", DeviceKind::Device, now).is_ok());
        assert!(
            pairing
                .pair(&pin, "phone", DeviceKind::Device, now)
                .is_err()
        );
    }

    #[test]
    fn a_ticket_pairs_one_device_once_before_it_expires() {
        let mut pairing = Pairing::new(Connection::open_in_memory().unwrap()).unwrap();
        let now = Instant::now();
        assert!(
            pairing
                .pair_with_ticket("missing", "PC", true, now)
                .is_err()
        );

        let ticket = pairing.issue_ticket(now).unwrap();
        assert_eq!(ticket.len(), 64);
        let (device, token) = pairing
            .pair_with_ticket(&ticket, " PC ", true, now)
            .unwrap();
        assert_eq!(device.name, "PC");
        assert_eq!(device.kind, DeviceKind::Device);
        assert_eq!(device.unlock, UnlockMethod::None);
        assert!(pairing.authenticate(&token).unwrap().is_some());
        assert!(pairing.pair_with_ticket(&ticket, "PC", true, now).is_err());

        let ticket = pairing.issue_ticket(now).unwrap();
        assert!(
            pairing
                .pair_with_ticket(&ticket, "PC", true, now + TICKET_LIFETIME)
                .is_err()
        );

        // A wrong ticket uses up the one issued.
        let ticket = pairing.issue_ticket(now).unwrap();
        assert!(
            pairing
                .pair_with_ticket("incorrect", "PC", true, now)
                .is_err()
        );
        assert!(pairing.pair_with_ticket(&ticket, "PC", true, now).is_err());

        // So does one from another PC, which the ticket has leaked to.
        let ticket = pairing.issue_ticket(now).unwrap();
        assert!(pairing.pair_with_ticket(&ticket, "PC", false, now).is_err());
        assert!(pairing.pair_with_ticket(&ticket, "PC", true, now).is_err());
        assert_eq!(pairing.list().unwrap().len(), 1);
    }

    #[test]
    fn devices_paired_before_node_binding_and_unlocking_gain_their_columns() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE paired_devices (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                credential_hash BLOB UNIQUE NOT NULL
            ) STRICT;
            INSERT INTO paired_devices VALUES ('0123456789abcdef0123456789abcdef', 'Phone', x'00');",
        )
        .unwrap();
        let pairing = Pairing::new(db).unwrap();
        let devices = pairing.list().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].node_id, None);
        assert_eq!(devices[0].unlock, UnlockMethod::None);
        assert_eq!(devices[0].background_lock_seconds, DEFAULT_BACKGROUND_LOCK);
        assert_eq!(devices[0].kind, DeviceKind::Device);
    }

    #[test]
    fn a_pin_pairs_only_the_kind_it_was_issued_for() {
        let now = Instant::now();
        let mut pairing = Pairing::new(Connection::open_in_memory().unwrap()).unwrap();
        let pin = pairing.begin(now, DeviceKind::Hub).unwrap();
        assert!(
            pairing
                .pair(&pin, "Phone", DeviceKind::Device, now)
                .is_err()
        );
        let (hub, token) = pairing.pair(&pin, "PC", DeviceKind::Hub, now).unwrap();
        assert_eq!(hub.kind, DeviceKind::Hub);
        assert_eq!(
            pairing.authenticate(&token).unwrap().unwrap().kind,
            DeviceKind::Hub
        );

        let pin = pairing.begin(now, DeviceKind::Device).unwrap();
        assert!(pairing.pair(&pin, "PC", DeviceKind::Hub, now).is_err());
        let (device, _) = pairing
            .pair(&pin, "Phone", DeviceKind::Device, now)
            .unwrap();
        assert_eq!(device.kind, DeviceKind::Device);

        let pin = pairing.begin(now, DeviceKind::Admin).unwrap();
        assert!(pairing.pair(&pin, "PC", DeviceKind::Hub, now).is_err());
        let (_, token) = pairing.pair(&pin, "PC", DeviceKind::Admin, now).unwrap();
        assert_eq!(
            pairing.authenticate(&token).unwrap().unwrap().kind,
            DeviceKind::Admin
        );
    }

    #[test]
    fn credentials_persist_as_hashes_and_can_be_revoked() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("devices.sqlite3");
        let now = Instant::now();
        let mut pairing = Pairing::new(Connection::open(&path).unwrap()).unwrap();
        let pin = pairing.begin(now, DeviceKind::Device).unwrap();
        assert!(pairing.pair(&pin, " ", DeviceKind::Device, now).is_err());
        assert!(
            pairing
                .pair(&pin, "phone\nother", DeviceKind::Device, now)
                .is_err()
        );
        assert!(
            pairing
                .pair(&pin, &"x".repeat(129), DeviceKind::Device, now)
                .is_err()
        );
        let (device, token) = pairing
            .pair(&pin, " Phone ", DeviceKind::Device, now)
            .unwrap();
        assert_eq!(device.name, "Phone");
        assert!(pairing.authenticate("not-a-token").unwrap().is_none());
        let stored: Vec<u8> = pairing
            .db
            .query_row("SELECT credential_hash FROM paired_devices", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, digest(&SHA256, token.as_bytes()).as_ref());
        assert_ne!(stored, token.as_bytes());
        drop(pairing);

        let mut pairing = Pairing::new(Connection::open(&path).unwrap()).unwrap();
        assert_eq!(pairing.list().unwrap().len(), 1);
        let authenticated = pairing.authenticate(&token).unwrap().unwrap();
        assert_eq!(authenticated.id, device.id);
        assert_eq!(authenticated.node_id, None);
        assert!(pairing.bind_node(&device.id, "node-a").unwrap());
        assert!(!pairing.bind_node(&device.id, "node-b").unwrap());
        assert_eq!(
            pairing
                .authenticate(&token)
                .unwrap()
                .unwrap()
                .node_id
                .as_deref(),
            Some("node-a")
        );
        assert!(
            pairing
                .set_unlock(&device.id, UnlockMethod::Passkey)
                .unwrap()
        );
        assert_eq!(
            pairing.authenticate(&token).unwrap().unwrap().unlock,
            UnlockMethod::Passkey
        );
        assert!(
            !pairing
                .set_unlock("unknown", UnlockMethod::Passkey)
                .unwrap()
        );
        assert_eq!(
            pairing
                .authenticate(&token)
                .unwrap()
                .unwrap()
                .background_lock_seconds,
            DEFAULT_BACKGROUND_LOCK
        );
        assert!(pairing.set_background_lock(&device.id, 0).unwrap());
        assert_eq!(
            pairing
                .authenticate(&token)
                .unwrap()
                .unwrap()
                .background_lock_seconds,
            0
        );
        assert!(pairing.set_background_lock(&device.id, 30).is_err());
        assert!(!pairing.set_background_lock("unknown", 60).unwrap());
        // A time that is not a choice, such as one written by a later version, locks at once.
        pairing
            .db
            .execute("UPDATE paired_devices SET background_lock = 45", [])
            .unwrap();
        assert_eq!(pairing.list().unwrap()[0].background_lock_seconds, 0);
        assert!(pairing.revoke(&device.id).unwrap());
        assert!(!pairing.revoke(&device.id).unwrap());
        assert!(pairing.authenticate(&token).unwrap().is_none());
    }
}
