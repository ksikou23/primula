//! Checks the passkey registrations and assertions that a browser returns from the WebAuthn API.
//!
//! Only what Primula needs is supported: ES256 and RS256 keys, with user verification required.
//! Attestation is not requested, so the authenticator's attestation statement is ignored.

use ciborium::Value;
use ring::{
    digest::{SHA256, digest},
    signature::{self, RsaPublicKeyComponents, UnparsedPublicKey},
};
use serde::Deserialize;
use std::{fmt, io::Cursor};
use subtle::ConstantTimeEq;

/// The COSE algorithm of ES256: ECDSA with P-256 and SHA-256.
pub(crate) const ES256: i64 = -7;
/// The COSE algorithm of RS256: RSASSA-PKCS1-v1_5 with SHA-256.
pub(crate) const RS256: i64 = -257;

const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const ATTESTED_CREDENTIAL: u8 = 0x40;

/// Why a registration or assertion was rejected, as a code recorded in the audit log.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rejected(pub(crate) &'static str);

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for Rejected {}

/// The relying party a passkey belongs to: the remote's origin and its host name.
pub(crate) struct RelyingParty<'a> {
    pub(crate) origin: &'a str,
    pub(crate) id: &'a str,
}

/// A passkey's credential ID and public key, as a registration returns them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NewPasskey {
    pub(crate) id: Vec<u8>,
    /// The public key in its COSE encoding.
    pub(crate) public_key: Vec<u8>,
    pub(crate) algorithm: i64,
    pub(crate) sign_count: u32,
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin", default)]
    cross_origin: bool,
}

fn check_client_data(
    client_data_json: &[u8],
    kind: &str,
    relying_party: &RelyingParty<'_>,
    challenge: &[u8],
) -> Result<(), Rejected> {
    let data: ClientData =
        serde_json::from_slice(client_data_json).map_err(|_| Rejected("invalid_client_data"))?;
    let sent = base64_url(&data.challenge).ok_or(Rejected("invalid_client_data"))?;
    if data.kind != kind {
        return Err(Rejected("invalid_client_data"));
    }
    if sent.len() != challenge.len() || !bool::from(sent.ct_eq(challenge)) {
        return Err(Rejected("challenge_mismatch"));
    }
    if data.origin != relying_party.origin || data.cross_origin {
        return Err(Rejected("origin_mismatch"));
    }
    Ok(())
}

/// The challenge a client says it answered, to find which of a device's challenges to check
/// against. The answer is verified against the stored challenge afterwards as before.
pub(crate) fn answered_challenge(client_data_json: &[u8]) -> Option<Vec<u8>> {
    let data: ClientData = serde_json::from_slice(client_data_json).ok()?;
    base64_url(&data.challenge)
}

fn base64_url(value: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .ok()
}

/// The parts of authenticator data that every operation checks.
struct AuthenticatorData<'a> {
    flags: u8,
    sign_count: u32,
    /// What follows the fixed header: the attested credential and extensions.
    rest: &'a [u8],
}

fn authenticator_data<'a>(
    data: &'a [u8],
    relying_party: &RelyingParty<'_>,
) -> Result<AuthenticatorData<'a>, Rejected> {
    if data.len() < 37 {
        return Err(Rejected("invalid_authenticator_data"));
    }
    let expected = digest(&SHA256, relying_party.id.as_bytes());
    if data[..32] != *expected.as_ref() {
        return Err(Rejected("relying_party_mismatch"));
    }
    let flags = data[32];
    if flags & USER_PRESENT == 0 || flags & USER_VERIFIED == 0 {
        return Err(Rejected("user_not_verified"));
    }
    Ok(AuthenticatorData {
        flags,
        sign_count: u32::from_be_bytes([data[33], data[34], data[35], data[36]]),
        rest: &data[37..],
    })
}

/// Checks a registration's client data and attestation object, and returns the new passkey.
pub(crate) fn register(
    relying_party: &RelyingParty<'_>,
    challenge: &[u8],
    client_data_json: &[u8],
    attestation_object: &[u8],
) -> Result<NewPasskey, Rejected> {
    check_client_data(
        client_data_json,
        "webauthn.create",
        relying_party,
        challenge,
    )?;
    let invalid = || Rejected("invalid_attestation");
    let object: Value = ciborium::from_reader(attestation_object).map_err(|_| invalid())?;
    let auth_data = object
        .as_map()
        .and_then(|entries| {
            entries
                .iter()
                .find(|(key, _)| key.as_text() == Some("authData"))
        })
        .and_then(|(_, value)| value.as_bytes())
        .ok_or_else(invalid)?;
    let data = authenticator_data(auth_data, relying_party)?;
    if data.flags & ATTESTED_CREDENTIAL == 0 || data.rest.len() < 18 {
        return Err(invalid());
    }
    // The authenticator's AAGUID comes first and is not used.
    let id_length = usize::from(u16::from_be_bytes([data.rest[16], data.rest[17]]));
    let rest = &data.rest[18..];
    if id_length == 0 || id_length > 1023 || rest.len() < id_length {
        return Err(invalid());
    }
    let (id, key) = rest.split_at(id_length);
    // Extensions may follow the key, so the key ends where its encoding does.
    let mut cursor = Cursor::new(key);
    let decoded: Value = ciborium::from_reader(&mut cursor).map_err(|_| invalid())?;
    let public_key = key[..cursor.position() as usize].to_vec();
    let algorithm = PublicKey::parse(&decoded)?.algorithm();
    Ok(NewPasskey {
        id: id.to_vec(),
        public_key,
        algorithm,
        sign_count: data.sign_count,
    })
}

/// Checks an assertion made with a registered passkey, and returns its new signature counter.
pub(crate) fn authenticate(
    relying_party: &RelyingParty<'_>,
    challenge: &[u8],
    public_key: &[u8],
    stored_sign_count: u32,
    client_data_json: &[u8],
    auth_data: &[u8],
    signature: &[u8],
) -> Result<u32, Rejected> {
    check_client_data(client_data_json, "webauthn.get", relying_party, challenge)?;
    let data = authenticator_data(auth_data, relying_party)?;
    let key: Value =
        ciborium::from_reader(public_key).map_err(|_| Rejected("invalid_public_key"))?;
    let mut message = auth_data.to_vec();
    message.extend_from_slice(digest(&SHA256, client_data_json).as_ref());
    PublicKey::parse(&key)?.verify(&message, signature)?;
    // Synced passkeys always report zero; otherwise the counter must grow, or the key was cloned.
    if (data.sign_count != 0 || stored_sign_count != 0) && data.sign_count <= stored_sign_count {
        return Err(Rejected("sign_count_mismatch"));
    }
    Ok(data.sign_count)
}

enum PublicKey {
    Es256 { point: Vec<u8> },
    Rs256 { n: Vec<u8>, e: Vec<u8> },
}

impl PublicKey {
    fn parse(key: &Value) -> Result<Self, Rejected> {
        let invalid = || Rejected("invalid_public_key");
        let entries = key.as_map().ok_or_else(invalid)?;
        let field = |label: i64| {
            entries
                .iter()
                .find(|(key, _)| key.as_integer() == Some(label.into()))
                .map(|(_, value)| value)
        };
        let integer = |label| {
            field(label)
                .and_then(Value::as_integer)
                .and_then(|value| i64::try_from(value).ok())
        };
        let bytes = |label| field(label).and_then(Value::as_bytes);
        match (integer(1), integer(3)) {
            // An EC2 key on P-256 (curve 1).
            (Some(2), Some(ES256)) if integer(-1) == Some(1) => {
                let (x, y) = (
                    bytes(-2).ok_or_else(invalid)?,
                    bytes(-3).ok_or_else(invalid)?,
                );
                if x.len() != 32 || y.len() != 32 {
                    return Err(invalid());
                }
                let mut point = vec![0x04];
                point.extend_from_slice(x);
                point.extend_from_slice(y);
                Ok(Self::Es256 { point })
            }
            // An RSA key.
            (Some(3), Some(RS256)) => {
                let trim = |value: &[u8]| {
                    let start = value.iter().take_while(|byte| **byte == 0).count();
                    value[start..].to_vec()
                };
                let n = trim(bytes(-1).ok_or_else(invalid)?);
                let e = trim(bytes(-2).ok_or_else(invalid)?);
                // RSA keys shorter than 2048 bits are too weak to accept.
                if n.len() < 256 || n.len() > 1024 || e.is_empty() || e.len() > 4 {
                    return Err(invalid());
                }
                Ok(Self::Rs256 { n, e })
            }
            _ => Err(Rejected("unsupported_algorithm")),
        }
    }

    fn algorithm(&self) -> i64 {
        match self {
            Self::Es256 { .. } => ES256,
            Self::Rs256 { .. } => RS256,
        }
    }

    fn verify(&self, message: &[u8], signature_bytes: &[u8]) -> Result<(), Rejected> {
        let result = match self {
            Self::Es256 { point } => {
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, point)
                    .verify(message, signature_bytes)
            }
            Self::Rs256 { n, e } => RsaPublicKeyComponents { n, e }.verify(
                &signature::RSA_PKCS1_2048_8192_SHA256,
                message,
                signature_bytes,
            ),
        };
        result.map_err(|_| Rejected("invalid_signature"))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;
    use ring::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair, RsaKeyPair},
    };

    pub(crate) const ORIGIN: &str = "https://primula.example.ts.net";
    pub(crate) const RP_ID: &str = "primula.example.ts.net";

    /// A 2048-bit RSA key in PKCS #1 DER, made for these tests only.
    const RSA_TEST_KEY: &str = include_str!("../tests/data/rsa-test-key.der.b64");

    fn relying_party() -> RelyingParty<'static> {
        RelyingParty {
            origin: ORIGIN,
            id: RP_ID,
        }
    }

    pub(crate) fn encode(value: &[u8]) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value)
    }

    fn cbor(value: &Value) -> Vec<u8> {
        let mut bytes = Vec::new();
        ciborium::into_writer(value, &mut bytes).unwrap();
        bytes
    }

    pub(crate) fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::json!({ "type": kind, "challenge": encode(challenge), "origin": origin })
            .to_string()
            .into_bytes()
    }

    fn header(rp_id: &str, flags: u8, sign_count: u32) -> Vec<u8> {
        let mut data = digest(&SHA256, rp_id.as_bytes()).as_ref().to_vec();
        data.push(flags);
        data.extend_from_slice(&sign_count.to_be_bytes());
        data
    }

    /// A software authenticator holding one passkey, standing in for a device's.
    pub(crate) struct TestAuthenticator {
        key: Key,
        pub(crate) id: Vec<u8>,
        pub(crate) sign_count: u32,
    }

    enum Key {
        Ecdsa(EcdsaKeyPair),
        Rsa(RsaKeyPair),
    }

    impl TestAuthenticator {
        pub(crate) fn es256() -> Self {
            let random = SystemRandom::new();
            let pkcs8 =
                EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
            let key =
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &random)
                    .unwrap();
            let mut id = vec![0; 16];
            getrandom::fill(&mut id).unwrap();
            Self {
                key: Key::Ecdsa(key),
                id,
                sign_count: 0,
            }
        }

        fn rs256() -> Self {
            let der = base64::engine::general_purpose::STANDARD
                .decode(RSA_TEST_KEY.trim())
                .unwrap();
            Self {
                key: Key::Rsa(RsaKeyPair::from_der(&der).unwrap()),
                id: vec![7; 20],
                sign_count: 0,
            }
        }

        fn cose_key(&self) -> Value {
            let entry = |label: i64, value: Value| (Value::Integer(label.into()), value);
            match &self.key {
                Key::Ecdsa(key) => {
                    let point = key.public_key().as_ref();
                    Value::Map(vec![
                        entry(1, Value::Integer(2.into())),
                        entry(3, Value::Integer(ES256.into())),
                        entry(-1, Value::Integer(1.into())),
                        entry(-2, Value::Bytes(point[1..33].to_vec())),
                        entry(-3, Value::Bytes(point[33..].to_vec())),
                    ])
                }
                Key::Rsa(key) => {
                    let components: RsaPublicKeyComponents<Vec<u8>> = key.public().into();
                    Value::Map(vec![
                        entry(1, Value::Integer(3.into())),
                        entry(3, Value::Integer(RS256.into())),
                        entry(-1, Value::Bytes(components.n)),
                        entry(-2, Value::Bytes(components.e)),
                    ])
                }
            }
        }

        /// The attestation object of a registration for `rp_id`, with the given flags.
        pub(crate) fn attestation(&self, rp_id: &str, flags: u8) -> Vec<u8> {
            let mut data = header(rp_id, flags | ATTESTED_CREDENTIAL, self.sign_count);
            data.extend_from_slice(&[0; 16]);
            data.extend_from_slice(&(self.id.len() as u16).to_be_bytes());
            data.extend_from_slice(&self.id);
            data.extend_from_slice(&cbor(&self.cose_key()));
            cbor(&Value::Map(vec![
                (Value::Text("fmt".into()), Value::Text("none".into())),
                (Value::Text("attStmt".into()), Value::Map(Vec::new())),
                (Value::Text("authData".into()), Value::Bytes(data)),
            ]))
        }

        /// The authenticator data and signature of an assertion over `client_data_json`.
        pub(crate) fn assert(
            &mut self,
            rp_id: &str,
            flags: u8,
            client_data_json: &[u8],
        ) -> (Vec<u8>, Vec<u8>) {
            if self.sign_count != 0 {
                self.sign_count += 1;
            }
            let data = header(rp_id, flags, self.sign_count);
            let mut message = data.clone();
            message.extend_from_slice(digest(&SHA256, client_data_json).as_ref());
            let random = SystemRandom::new();
            let signature = match &self.key {
                Key::Ecdsa(key) => key.sign(&random, &message).unwrap().as_ref().to_vec(),
                Key::Rsa(key) => {
                    let mut signature = vec![0; key.public().modulus_len()];
                    key.sign(
                        &signature::RSA_PKCS1_SHA256,
                        &random,
                        &message,
                        &mut signature,
                    )
                    .unwrap();
                    signature
                }
            };
            (data, signature)
        }
    }

    pub(crate) const VERIFIED: u8 = USER_PRESENT | USER_VERIFIED;

    #[test]
    fn registered_passkeys_verify_their_assertions() {
        for mut authenticator in [TestAuthenticator::es256(), TestAuthenticator::rs256()] {
            let challenge = [1; 32];
            let passkey = register(
                &relying_party(),
                &challenge,
                &client_data("webauthn.create", &challenge, ORIGIN),
                &authenticator.attestation(RP_ID, VERIFIED),
            )
            .unwrap();
            assert_eq!(passkey.id, authenticator.id);
            let expected = match authenticator.key {
                Key::Ecdsa(_) => ES256,
                Key::Rsa(_) => RS256,
            };
            assert_eq!(passkey.algorithm, expected);
            let challenge = [2; 32];
            let client = client_data("webauthn.get", &challenge, ORIGIN);
            let (data, signature) = authenticator.assert(RP_ID, VERIFIED, &client);
            let verify = |challenge: &[u8], client: &[u8], data: &[u8], signature: &[u8]| {
                authenticate(
                    &relying_party(),
                    challenge,
                    &passkey.public_key,
                    0,
                    client,
                    data,
                    signature,
                )
            };
            assert_eq!(verify(&challenge, &client, &data, &signature), Ok(0));
            assert_eq!(
                verify(&[3; 32], &client, &data, &signature),
                Err(Rejected("challenge_mismatch"))
            );
            let mut tampered = signature.clone();
            *tampered.last_mut().unwrap() ^= 1;
            assert_eq!(
                verify(&challenge, &client, &data, &tampered),
                Err(Rejected("invalid_signature"))
            );
            let other = client_data("webauthn.get", &challenge, "https://other.example.ts.net");
            let (data, signature) = authenticator.assert(RP_ID, VERIFIED, &other);
            assert_eq!(
                verify(&challenge, &other, &data, &signature),
                Err(Rejected("origin_mismatch"))
            );
            let (data, signature) = authenticator.assert("other.example.ts.net", VERIFIED, &client);
            assert_eq!(
                verify(&challenge, &client, &data, &signature),
                Err(Rejected("relying_party_mismatch"))
            );
            let (data, signature) = authenticator.assert(RP_ID, USER_PRESENT, &client);
            assert_eq!(
                verify(&challenge, &client, &data, &signature),
                Err(Rejected("user_not_verified"))
            );
            let created = client_data("webauthn.create", &challenge, ORIGIN);
            let (data, signature) = authenticator.assert(RP_ID, VERIFIED, &created);
            assert_eq!(
                verify(&challenge, &created, &data, &signature),
                Err(Rejected("invalid_client_data"))
            );
        }
    }

    #[test]
    fn counting_authenticators_must_count_up() {
        let mut authenticator = TestAuthenticator::es256();
        authenticator.sign_count = 5;
        let challenge = [1; 32];
        let passkey = register(
            &relying_party(),
            &challenge,
            &client_data("webauthn.create", &challenge, ORIGIN),
            &authenticator.attestation(RP_ID, VERIFIED),
        )
        .unwrap();
        assert_eq!(passkey.sign_count, 5);
        let client = client_data("webauthn.get", &challenge, ORIGIN);
        let (data, signature) = authenticator.assert(RP_ID, VERIFIED, &client);
        let verify = |stored| {
            authenticate(
                &relying_party(),
                &challenge,
                &passkey.public_key,
                stored,
                &client,
                &data,
                &signature,
            )
        };
        assert_eq!(verify(5), Ok(6));
        assert_eq!(verify(6), Err(Rejected("sign_count_mismatch")));
    }

    #[test]
    fn registrations_need_a_verified_user_and_a_supported_key() {
        let authenticator = TestAuthenticator::es256();
        let challenge = [1; 32];
        let client = client_data("webauthn.create", &challenge, ORIGIN);
        assert_eq!(
            register(
                &relying_party(),
                &challenge,
                &client,
                &authenticator.attestation(RP_ID, USER_PRESENT),
            ),
            Err(Rejected("user_not_verified"))
        );
        assert_eq!(
            register(
                &relying_party(),
                &challenge,
                &client_data("webauthn.get", &challenge, ORIGIN),
                &authenticator.attestation(RP_ID, VERIFIED),
            ),
            Err(Rejected("invalid_client_data"))
        );
        let mut unsupported = authenticator.cose_key();
        if let Value::Map(entries) = &mut unsupported {
            entries[1].1 = Value::Integer((-8).into());
        }
        assert_eq!(
            PublicKey::parse(&unsupported).err(),
            Some(Rejected("unsupported_algorithm"))
        );
        assert_eq!(
            register(&relying_party(), &challenge, &client, b"not cbor"),
            Err(Rejected("invalid_attestation"))
        );
    }
}
