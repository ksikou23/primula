//! Locks paired devices that require it until their user unlocks them with a passkey.
//!
//! Passkeys belong to the PC's owner rather than to one device, so a passkey synced between the
//! owner's devices unlocks each of them. The device credential and its Tailscale node still decide
//! which devices may connect; a passkey only confirms that the owner is the one using the device.

use crate::webauthn::NewPasskey;
use ring::digest::{SHA256, digest};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    error::Error,
    time::{Duration, Instant},
};

/// How long an unlocked device may go without being used. Watching a stream counts as use.
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(600);
/// How long the PC accepts a passkey registration after the user allows one.
pub(crate) const REGISTRATION_LIFETIME: Duration = Duration::from_secs(300);
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(300);
const MAX_PASSKEYS: i64 = 32;

/// What a device needs before it may use the remote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnlockMethod {
    #[default]
    None,
    Passkey,
}

impl UnlockMethod {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Passkey => "passkey",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "passkey" => Some(Self::Passkey),
            _ => None,
        }
    }
}

/// A registered passkey as the PC lists it.
#[derive(Serialize)]
pub(crate) struct Passkey {
    /// The credential ID, in unpadded base64url.
    pub(crate) id: String,
    /// The name of the device it was registered from.
    pub(crate) name: String,
    pub(crate) created_at: i64,
    pub(crate) last_used_at: Option<i64>,
}

pub(crate) fn encode_id(id: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id)
}

pub(crate) fn decode_id(id: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(id)
        .ok()
        .filter(|id| !id.is_empty() && id.len() <= 1023)
}

pub(crate) struct Passkeys {
    db: Connection,
}

/// What verifying a passkey's assertion needs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StoredKey {
    /// The public key in its COSE encoding.
    pub(crate) public_key: Vec<u8>,
    pub(crate) sign_count: u32,
}

impl Passkeys {
    pub(crate) fn new(db: Connection) -> Result<Self, Box<dyn Error>> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS passkeys (
                id BLOB PRIMARY KEY NOT NULL,
                public_key BLOB NOT NULL,
                algorithm INTEGER NOT NULL,
                sign_count INTEGER NOT NULL,
                name TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER
            ) STRICT;",
        )?;
        Ok(Self { db })
    }

    /// The credential IDs of every registered passkey.
    pub(crate) fn ids(&self) -> Result<Vec<Vec<u8>>, Box<dyn Error>> {
        let mut query = self
            .db
            .prepare("SELECT id FROM passkeys ORDER BY created_at, id")?;
        let ids = query
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    pub(crate) fn list(&self) -> Result<Vec<Passkey>, Box<dyn Error>> {
        let mut query = self.db.prepare(
            "SELECT id, name, created_at, last_used_at FROM passkeys ORDER BY created_at, id",
        )?;
        let passkeys = query
            .query_map([], |row| {
                Ok(Passkey {
                    id: encode_id(&row.get::<_, Vec<u8>>(0)?),
                    name: row.get(1)?,
                    created_at: row.get(2)?,
                    last_used_at: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(passkeys)
    }

    pub(crate) fn add(
        &mut self,
        passkey: &NewPasskey,
        name: &str,
        now: i64,
    ) -> Result<(), Box<dyn Error>> {
        let count: i64 = self
            .db
            .query_row("SELECT COUNT(*) FROM passkeys", [], |row| row.get(0))?;
        if count >= MAX_PASSKEYS {
            return Err("Too many passkeys".into());
        }
        self.db.execute(
            "INSERT INTO passkeys (id, public_key, algorithm, sign_count, name, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                passkey.id,
                passkey.public_key,
                passkey.algorithm,
                passkey.sign_count,
                name,
                now
            ],
        )?;
        Ok(())
    }

    pub(crate) fn key(&self, id: &[u8]) -> Result<Option<StoredKey>, Box<dyn Error>> {
        Ok(self
            .db
            .query_row(
                "SELECT public_key, sign_count FROM passkeys WHERE id = ?1",
                [id],
                |row| {
                    Ok(StoredKey {
                        public_key: row.get(0)?,
                        sign_count: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn used(
        &mut self,
        id: &[u8],
        sign_count: u32,
        now: i64,
    ) -> Result<(), Box<dyn Error>> {
        self.db.execute(
            "UPDATE passkeys SET sign_count = ?2, last_used_at = ?3 WHERE id = ?1",
            params![id, sign_count, now],
        )?;
        Ok(())
    }

    pub(crate) fn delete(&mut self, id: &str) -> Result<bool, Box<dyn Error>> {
        let id = decode_id(id).ok_or("Invalid passkey ID")?;
        Ok(self
            .db
            .execute("DELETE FROM passkeys WHERE id = ?1", [id])?
            == 1)
    }
}

/// How long a device may stay in the background, in seconds, before it locks on returning. The
/// app enforces it, since only it knows when it is in the background; 0 locks on every return.
pub(crate) const BACKGROUND_LOCK_CHOICES: [u32; 5] = [0, 60, 120, 300, 600];
pub(crate) const DEFAULT_BACKGROUND_LOCK: u32 = 120;

/// The most challenges a device can hold at once. A device may fetch new options while it still
/// answers earlier ones, such as when iOS hides and shows the page around the passkey sheet.
const MAX_CHALLENGES: usize = 4;

/// What a challenge is for, so that one is not accepted for the other.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Unlock,
    Register,
}

struct Challenge {
    bytes: [u8; 32],
    purpose: Purpose,
    expires: Instant,
}

struct Session {
    device_id: String,
    last_active: Instant,
}

/// Unlocked devices, challenges and the registration window. They are kept in memory only, so
/// restarting the remote locks every device again.
#[derive(Default)]
pub(crate) struct Unlocks {
    /// Unlocked sessions by the SHA-256 hash of their token.
    sessions: HashMap<Vec<u8>, Session>,
    /// Outstanding challenges by device, oldest first.
    challenges: HashMap<String, Vec<Challenge>>,
    registration_until: Option<Instant>,
}

impl Unlocks {
    /// Issues a new challenge for a device, dropping its oldest one past `MAX_CHALLENGES`.
    pub(crate) fn challenge(
        &mut self,
        device_id: &str,
        purpose: Purpose,
        now: Instant,
    ) -> Result<[u8; 32], Box<dyn Error>> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("Random generation failed: {error}"))?;
        for challenges in self.challenges.values_mut() {
            challenges.retain(|challenge| challenge.expires > now);
        }
        self.challenges
            .retain(|_, challenges| !challenges.is_empty());
        let challenges = self.challenges.entry(device_id.to_owned()).or_default();
        if challenges.len() >= MAX_CHALLENGES {
            challenges.remove(0);
        }
        challenges.push(Challenge {
            bytes,
            purpose,
            expires: now + CHALLENGE_LIFETIME,
        });
        Ok(bytes)
    }

    /// Takes the device's challenge for `purpose` that the client says it `answered`. Each can be
    /// answered only once.
    pub(crate) fn take_challenge(
        &mut self,
        device_id: &str,
        purpose: Purpose,
        answered: &[u8],
        now: Instant,
    ) -> Option<[u8; 32]> {
        let challenges = self.challenges.get_mut(device_id)?;
        let index = challenges
            .iter()
            .position(|challenge| challenge.bytes == answered)?;
        let challenge = challenges.remove(index);
        (challenge.purpose == purpose && challenge.expires > now).then_some(challenge.bytes)
    }

    pub(crate) fn open_registration(&mut self, now: Instant) {
        self.registration_until = Some(now + REGISTRATION_LIFETIME);
    }

    pub(crate) fn registration_open(&self, now: Instant) -> bool {
        self.registration_until.is_some_and(|until| now < until)
    }

    pub(crate) fn close_registration(&mut self) {
        self.registration_until = None;
    }

    /// Unlocks a device, and returns the token of its new session.
    pub(crate) fn unlock(
        &mut self,
        device_id: &str,
        now: Instant,
    ) -> Result<String, Box<dyn Error>> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("Random generation failed: {error}"))?;
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        self.sessions
            .retain(|_, session| now.duration_since(session.last_active) < IDLE_LIMIT);
        self.sessions.insert(
            hash(&token),
            Session {
                device_id: device_id.to_owned(),
                last_active: now,
            },
        );
        Ok(token)
    }

    /// Whether `token` keeps a device unlocked. Being `active` counts as use and extends the
    /// session; a session unused for longer than `IDLE_LIMIT` ends.
    pub(crate) fn check(
        &mut self,
        token: Option<&str>,
        device_id: &str,
        active: bool,
        now: Instant,
    ) -> bool {
        let Some(key) = token.map(hash) else {
            return false;
        };
        let Some(session) = self.sessions.get_mut(&key) else {
            return false;
        };
        if session.device_id != device_id {
            return false;
        }
        if now.duration_since(session.last_active) >= IDLE_LIMIT {
            self.sessions.remove(&key);
            return false;
        }
        if active {
            session.last_active = now;
        }
        true
    }

    /// Ends every unlocked session of a device. Its challenges stay: the app locks itself on
    /// returning from the background while it already fetches options to unlock again, and the
    /// lock may reach the PC after them.
    pub(crate) fn lock(&mut self, device_id: &str) {
        self.sessions
            .retain(|_, session| session.device_id != device_id);
    }
}

fn hash(token: &str) -> Vec<u8> {
    digest(&SHA256, token.as_bytes()).as_ref().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_end_when_idle_unless_used_and_only_unlock_their_device() {
        let mut unlocks = Unlocks::default();
        let start = Instant::now();
        let token = unlocks.unlock("device-a", start).unwrap();
        assert!(unlocks.check(Some(&token), "device-a", false, start));
        assert!(!unlocks.check(Some(&token), "device-b", true, start));
        assert!(!unlocks.check(None, "device-a", true, start));
        assert!(!unlocks.check(Some("other"), "device-a", true, start));
        // Checking without use does not extend the session.
        let almost = start + IDLE_LIMIT - Duration::from_secs(1);
        assert!(unlocks.check(Some(&token), "device-a", false, almost));
        assert!(!unlocks.check(Some(&token), "device-a", true, start + IDLE_LIMIT));
        assert!(!unlocks.check(Some(&token), "device-a", true, start));

        let token = unlocks.unlock("device-a", start).unwrap();
        assert!(unlocks.check(Some(&token), "device-a", true, almost));
        assert!(unlocks.check(Some(&token), "device-a", false, start + IDLE_LIMIT));
        unlocks.lock("device-a");
        assert!(!unlocks.check(Some(&token), "device-a", true, almost));
    }

    #[test]
    fn challenges_are_answered_once_for_their_purpose_before_they_expire() {
        let mut unlocks = Unlocks::default();
        let now = Instant::now();
        let challenge = unlocks.challenge("device-a", Purpose::Unlock, now).unwrap();
        assert_eq!(
            unlocks.take_challenge("device-a", Purpose::Unlock, &challenge, now),
            Some(challenge)
        );
        assert_eq!(
            unlocks.take_challenge("device-a", Purpose::Unlock, &challenge, now),
            None
        );
        let register = unlocks
            .challenge("device-a", Purpose::Register, now)
            .unwrap();
        assert_eq!(
            unlocks.take_challenge("device-a", Purpose::Unlock, &register, now),
            None
        );
        let challenge = unlocks.challenge("device-a", Purpose::Unlock, now).unwrap();
        assert_eq!(
            unlocks.take_challenge("device-b", Purpose::Unlock, &challenge, now),
            None
        );
        assert_eq!(
            unlocks.take_challenge(
                "device-a",
                Purpose::Unlock,
                &challenge,
                now + CHALLENGE_LIFETIME
            ),
            None
        );
    }

    #[test]
    fn earlier_challenges_stay_answerable_after_new_ones() {
        let mut unlocks = Unlocks::default();
        let now = Instant::now();
        let challenges: Vec<_> = (0..MAX_CHALLENGES + 1)
            .map(|_| unlocks.challenge("device-a", Purpose::Unlock, now).unwrap())
            .collect();
        // The oldest is dropped past the limit; the others can each be answered, in any order.
        assert_eq!(
            unlocks.take_challenge("device-a", Purpose::Unlock, &challenges[0], now),
            None
        );
        for challenge in challenges[1..].iter().rev() {
            assert_eq!(
                unlocks.take_challenge("device-a", Purpose::Unlock, challenge, now),
                Some(*challenge)
            );
        }
    }

    #[test]
    fn registration_stays_open_for_its_lifetime() {
        let mut unlocks = Unlocks::default();
        let now = Instant::now();
        assert!(!unlocks.registration_open(now));
        unlocks.open_registration(now);
        assert!(unlocks.registration_open(now + REGISTRATION_LIFETIME - Duration::from_secs(1)));
        assert!(!unlocks.registration_open(now + REGISTRATION_LIFETIME));
        unlocks.close_registration();
        assert!(!unlocks.registration_open(now));
    }

    #[test]
    fn passkeys_are_stored_listed_used_and_deleted() {
        let mut passkeys = Passkeys::new(Connection::open_in_memory().unwrap()).unwrap();
        let passkey = NewPasskey {
            id: vec![1, 2, 3],
            public_key: vec![4, 5],
            algorithm: crate::webauthn::ES256,
            sign_count: 0,
        };
        passkeys.add(&passkey, "Tablet", 100).unwrap();
        assert!(passkeys.add(&passkey, "Tablet", 100).is_err());
        assert_eq!(passkeys.ids().unwrap(), vec![vec![1, 2, 3]]);
        let stored = |sign_count| StoredKey {
            public_key: vec![4, 5],
            sign_count,
        };
        assert_eq!(passkeys.key(&[1, 2, 3]).unwrap(), Some(stored(0)));
        passkeys.used(&[1, 2, 3], 7, 200).unwrap();
        let listed = passkeys.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "AQID");
        assert_eq!(listed[0].name, "Tablet");
        assert_eq!(listed[0].last_used_at, Some(200));
        assert_eq!(passkeys.key(&[1, 2, 3]).unwrap(), Some(stored(7)));
        assert!(passkeys.delete("AQID").unwrap());
        assert!(!passkeys.delete("AQID").unwrap());
        assert!(passkeys.delete("!").is_err());
    }
}
