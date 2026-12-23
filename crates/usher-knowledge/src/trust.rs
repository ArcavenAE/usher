//! The keys usher trusts to sign a knowledge update (AD-12).
//!
//! The list is built into the binary by `build.rs` from `USHER_TRUSTED_KEYS`,
//! with a `current` key and optionally a `next` one. A key that a release
//! drops is revoked. No key is stored in this repo; tests make a throwaway key
//! pair and trust its public half through [`TrustedKeys::for_tests`].

use sha3::{Digest, Sha3_256};
use usher_core::UsherError;

use crate::build_keys::{KEY_LEN, decode_key};

include!(concat!(env!("OUT_DIR"), "/trusted_keys.rs"));

/// A key id: the first 8 bytes of SHA3-256 over the 2592-byte public key, as 16
/// lowercase hex digits. A signature file names its key by this id.
pub(crate) fn key_id_hex(key: &[u8]) -> String {
    Sha3_256::digest(key)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One trusted key: its slot, the 2592-byte ML-DSA-87 public key and its id.
#[derive(Debug, Clone)]
pub(crate) struct TrustedKey {
    pub(crate) role: &'static str,
    pub(crate) key: [u8; KEY_LEN],
    pub(crate) id: String,
}

/// The set of keys a knowledge update may be signed with.
#[derive(Debug, Clone, Default)]
pub struct TrustedKeys {
    keys: Vec<TrustedKey>,
}

fn untrusted(why: impl Into<String>) -> UsherError {
    UsherError::new(
        "load trusted keys",
        "the build-time trusted-key list",
        why,
        "rebuild with a valid USHER_TRUSTED_KEYS",
    )
}

fn trusted_key(role: &'static str, base64: &str) -> Result<TrustedKey, UsherError> {
    let key = decode_key(base64).map_err(|why| {
        untrusted(format!(
            "the `{role}` key is not an ML-DSA-87 public key: {why}"
        ))
    })?;
    Ok(TrustedKey {
        role,
        id: key_id_hex(&key),
        key,
    })
}

impl TrustedKeys {
    /// The list built into this binary. It is empty in a build made without
    /// `USHER_TRUSTED_KEYS`, which then accepts no update.
    pub fn build_time() -> Result<Self, UsherError> {
        Self::from_pairs(TRUSTED_KEYS)
    }

    /// Reads role and base64 key pairs, the shape `build.rs` generates.
    pub(crate) fn from_pairs(pairs: &[(&str, &str)]) -> Result<Self, UsherError> {
        let mut keys = Vec::new();
        for (role, base64) in pairs {
            let role = match *role {
                "current" => "current",
                "next" => "next",
                other => return Err(untrusted(format!("`{other}` is not a key role"))),
            };
            keys.push(trusted_key(role, base64)?);
        }
        Ok(Self { keys })
    }

    /// Trusts a throwaway key, for tests only. A release build refuses the
    /// `test-keys` feature that exposes this.
    #[cfg(any(test, feature = "test-keys"))]
    pub fn for_tests(current: &str, next: Option<&str>) -> Result<Self, UsherError> {
        let mut keys = Vec::new();
        for (role, base64) in [Some(("current", current)), next.map(|n| ("next", n))]
            .into_iter()
            .flatten()
        {
            keys.push(trusted_key(role, base64)?);
        }
        Ok(Self { keys })
    }

    /// Whether no key is trusted.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(crate) fn keys(&self) -> &[TrustedKey] {
        &self.keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_keys::base64_decode;
    use usher_testkit::MlDsaSigner;

    #[test]
    fn base64_round_trips_known_vectors() {
        assert_eq!(base64_decode("Zm9vYmFy"), Some(b"foobar".to_vec()));
        assert_eq!(base64_decode("Zm8="), Some(b"fo".to_vec()));
        assert_eq!(base64_decode("Zg=="), Some(b"f".to_vec()));
        assert_eq!(base64_decode("Zm9"), None);
        assert_eq!(base64_decode("Zg==Zg=="), None);
        assert_eq!(base64_decode("Zg=A"), None);
        assert_eq!(base64_decode("Zm9*"), None);
    }

    #[test]
    fn a_generated_list_maps_to_trusted_keys_by_role() {
        let (current, next) = (
            MlDsaSigner::new().public_key_base64(),
            MlDsaSigner::new().public_key_base64(),
        );
        let keys = TrustedKeys::from_pairs(&[("current", &current), ("next", &next)])
            .expect("valid pairs");
        let roles: Vec<&str> = keys.keys().iter().map(|k| k.role).collect();
        assert_eq!(roles, ["current", "next"]);
        assert!(TrustedKeys::from_pairs(&[]).expect("empty").is_empty());
        assert!(TrustedKeys::from_pairs(&[("older", &current)]).is_err());
        assert!(TrustedKeys::from_pairs(&[("current", "Zm9vYmFy")]).is_err());
    }

    #[test]
    fn a_key_id_is_the_first_eight_bytes_of_sha3_256_in_lowercase_hex() {
        let signer = MlDsaSigner::from_seed([0; 32]);
        assert_eq!(key_id_hex(&signer.public_key_bytes()), "7c85a243530be895");
        let keys = TrustedKeys::for_tests(&signer.public_key_base64(), None).expect("keys");
        assert_eq!(keys.keys()[0].id, signer.key_id_hex());
    }

    #[test]
    fn a_build_without_the_variable_trusts_nothing() {
        // The test build sets no USHER_TRUSTED_KEYS (CI never does).
        if option_env!("USHER_TRUSTED_KEYS").is_none() {
            assert!(
                TrustedKeys::build_time()
                    .expect("empty list builds")
                    .is_empty()
            );
        }
    }
}
