//! The trusted-key list (`USHER_TRUSTED_KEYS`): its parser and the code it
//! generates. `build.rs` runs it at build time; a unit test includes the same
//! file, so a malformed key is shown to fail the validator the build script
//! calls.
//!
//! The format is `current:<base64>,next:<base64>`: exactly one `current` key,
//! at most one `next`, each an ML-DSA-87 public key (FIPS 204) as standard
//! padded base64 of its DER SubjectPublicKeyInfo, which is what
//! `openssl pkey -pubout -outform DER` writes: a fixed 22-byte prefix and the
//! 2592-byte key, 2614 bytes in all. An empty value is an empty list.

// `build.rs` calls `parse` and `render`; the test build of the crate calls
// `parse` only, so each side leaves something unused.
#![allow(dead_code)]

use fips204::{ml_dsa_87, traits::SerDes};

/// The length of an ML-DSA-87 public key as FIPS 204 encodes it.
pub const KEY_LEN: usize = ml_dsa_87::PK_LEN;

/// The DER prefix of an ML-DSA-87 SubjectPublicKeyInfo: a SEQUENCE of 2614
/// bytes, the algorithm identifier with OID 2.16.840.1.101.3.4.3.19, and a BIT
/// STRING that holds the key.
pub const SPKI_PREFIX: [u8; 22] = [
    0x30, 0x82, 0x0a, 0x32, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03,
    0x13, 0x03, 0x82, 0x0a, 0x21, 0x00,
];

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Decodes standard padded base64, or `None` on any other input. Whitespace
/// anywhere in the text, at its ends included, is other input.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let bytes = text.as_bytes();
    let last = bytes.len() / 4;
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let pad = chunk.iter().rev().take_while(|b| **b == b'=').count();
        if pad > 2 || (pad > 0 && index + 1 != last) {
            return None;
        }
        let mut n = 0u32;
        for (i, b) in chunk.iter().enumerate() {
            let value = if i >= 4 - pad {
                0
            } else {
                u32::try_from(ALPHABET.iter().position(|a| a == b)?).ok()?
            };
            n = (n << 6) | value;
        }
        let triple = n.to_be_bytes();
        out.extend_from_slice(&triple[1..4 - pad]);
    }
    Some(out)
}

/// The 2592-byte public key inside a base64 DER SubjectPublicKeyInfo, or why
/// the text is not one.
pub fn decode_key(base64: &str) -> Result<[u8; KEY_LEN], String> {
    let der = base64_decode(base64).ok_or("the text is not standard padded base64")?;
    if der.len() != SPKI_PREFIX.len() + KEY_LEN {
        return Err(format!(
            "it decodes to {} bytes, not {}",
            der.len(),
            SPKI_PREFIX.len() + KEY_LEN
        ));
    }
    let (prefix, key) = der.split_at(SPKI_PREFIX.len());
    if prefix != SPKI_PREFIX {
        return Err("its DER prefix does not name ML-DSA-87".to_string());
    }
    let key: [u8; KEY_LEN] = key.try_into().map_err(|_| "its key length is wrong")?;
    ml_dsa_87::PublicKey::try_from_bytes(key).map_err(str::to_string)?;
    Ok(key)
}

/// Which slot a trusted key fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The key releases are signed with now.
    Current,
    /// The key that takes over at the next rotation.
    Next,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Current => "current",
            Role::Next => "next",
        }
    }
}

/// One validated entry of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub role: Role,
    pub key: String,
}

/// Parses and validates the list. An empty or blank value gives an empty list.
pub fn parse(list: &str) -> Result<Vec<Entry>, String> {
    if list.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<Entry> = Vec::new();
    for raw in list.split(',') {
        // Whitespace around a whole entry (after a comma, before a newline) is
        // list syntax and is trimmed here on purpose. The key after the role
        // colon is not trimmed: `decode_key` reads it strictly.
        let item = raw.trim();
        let (role, key) = item.split_once(':').ok_or_else(|| {
            format!("entry `{item}` needs the form `current:<base64>` or `next:<base64>`")
        })?;
        let role = match role.trim() {
            "current" => Role::Current,
            "next" => Role::Next,
            other => {
                return Err(format!("entry role `{other}` must be `current` or `next`"));
            }
        };
        decode_key(key).map_err(|why| {
            format!(
                "the `{}` key is not an ML-DSA-87 public key: {why}",
                role.as_str()
            )
        })?;
        if entries.iter().any(|e| e.role == role) {
            return Err(format!("more than one `{}` key", role.as_str()));
        }
        if entries.iter().any(|e| e.key == key) {
            return Err(format!("the `{}` key repeats another entry", role.as_str()));
        }
        entries.push(Entry {
            role,
            key: key.to_string(),
        });
    }
    if !entries.iter().any(|e| e.role == Role::Current) {
        return Err("the list has a `next` key but no `current` key".to_string());
    }
    Ok(entries)
}

/// The rule for a release build: it must carry at least one trusted key and
/// must not enable the `test-keys` feature. Other profiles are not checked.
pub fn check_release(
    release: bool,
    test_keys_enabled: bool,
    entries: &[Entry],
) -> Result<(), String> {
    if release && entries.is_empty() {
        return Err(
            "a release build needs trusted keys: set USHER_TRUSTED_KEYS to `current:<base64>[,next:<base64>]`"
                .to_string(),
        );
    }
    if release && test_keys_enabled {
        return Err("a release build must not enable the `test-keys` feature".to_string());
    }
    Ok(())
}

/// The Rust source `build.rs` writes into `OUT_DIR`.
pub fn render(entries: &[Entry]) -> String {
    let mut out =
        String::from("/// Role and base64 ML-DSA-87 public key, from `USHER_TRUSTED_KEYS`.\n");
    out.push_str("pub(crate) const TRUSTED_KEYS: &[(&str, &str)] = &[\n");
    for entry in entries {
        out.push_str(&format!(
            "    ({:?}, {:?}),\n",
            entry.role.as_str(),
            entry.key
        ));
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use usher_testkit::{MlDsaSigner, Signer};

    /// A fresh ML-DSA-87 public key as the variable carries it: base64 of the DER
    /// SubjectPublicKeyInfo.
    fn key() -> String {
        MlDsaSigner::new().public_key_base64()
    }

    fn encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            let used = chunk.len() + 1;
            for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
                out.push(if i < used {
                    char::from(ALPHABET[((n >> shift) & 63) as usize])
                } else {
                    '='
                });
            }
        }
        out
    }

    #[test]
    fn a_blank_value_is_an_empty_list() {
        assert_eq!(parse("").expect("empty"), Vec::new());
        assert_eq!(parse("  \n").expect("blank"), Vec::new());
    }

    #[test]
    fn an_ml_dsa_87_key_is_accepted() {
        let good = key();
        let parsed = parse(&format!("current:{good}"));
        assert!(
            parsed.is_ok(),
            "a DER SubjectPublicKeyInfo ML-DSA-87 key must parse"
        );
    }

    #[test]
    fn current_and_next_parse_in_order() {
        let (current, next) = (key(), key());
        let parsed = parse(&format!("current:{current}, next:{next}"));
        assert!(parsed.is_ok(), "two ML-DSA-87 keys must parse");
        let list = parsed.unwrap_or_default();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].role, Role::Current);
        assert_eq!(list[0].key, current);
        assert_eq!(list[1].role, Role::Next);
    }

    #[test]
    fn a_key_of_the_wrong_length_is_refused() {
        let der = MlDsaSigner::new().public_key_der();
        for (what, bytes) in [
            ("one byte short", &der[..der.len() - 1]),
            ("the bare 2592-byte key", &der[22..]),
            ("the prefix alone", &der[..22]),
        ] {
            let why = parse(&format!("current:{}", encode(bytes))).expect_err(what);
            assert!(
                why.contains("not an ML-DSA-87 public key"),
                "{what}: the refusal does not say the key is not an ML-DSA-87 public key"
            );
        }
        let mut long = der.clone();
        long.push(0);
        let why = parse(&format!("current:{}", encode(&long))).expect_err("one byte long");
        assert!(
            why.contains("not an ML-DSA-87 public key"),
            "the refusal does not say the key is not an ML-DSA-87 public key"
        );
    }

    #[test]
    fn a_key_with_the_wrong_prefix_is_refused() {
        let der = MlDsaSigner::new().public_key_der();
        // Each prefix byte in turn: the length, the algorithm identifier and the
        // OID (whose last byte is 0x13 for ML-DSA-87 and 0x12 for ML-DSA-65).
        for index in 0..22 {
            let mut bad = der.clone();
            bad[index] ^= 0x01;
            let why = parse(&format!("current:{}", encode(&bad))).expect_err("bad prefix");
            assert!(
                why.contains("not an ML-DSA-87 public key"),
                "prefix byte {index}: the refusal does not say the key is not an ML-DSA-87 public key"
            );
        }
    }

    /// The list syntax tolerates whitespace around each entry, so a value set
    /// as `current:<key> , next:<key>` or with a trailing newline still parses.
    /// The key itself is read strictly: whitespace after the role colon or
    /// inside the key is refused.
    #[test]
    fn whitespace_around_an_entry_is_trimmed_and_inside_a_key_is_refused() {
        let (current, next) = (key(), key());
        for (what, list) in [
            (
                "spaces around the comma",
                format!("current:{current} , next:{next}"),
            ),
            (
                "a space after the comma",
                format!("current:{current}, next:{next}"),
            ),
            ("a leading space", format!(" current:{current}")),
            ("a trailing newline", format!("current:{current}\n")),
        ] {
            let parsed = parse(&list);
            assert!(parsed.is_ok(), "{what}: the list was refused");
        }
        for (what, list) in [
            (
                "a space after the role colon",
                format!("current: {current}"),
            ),
            (
                "a space after the next colon",
                format!("current:{current},next: {next}"),
            ),
            (
                "a space inside the key",
                format!("current:{} {}", &current[..8], &current[8..]),
            ),
        ] {
            assert!(parse(&list).is_err(), "{what}: the list was accepted");
        }
    }

    #[test]
    fn a_key_with_surrounding_whitespace_is_refused() {
        let good = key();
        for (what, text) in [
            ("a leading space", format!(" {good}")),
            ("a trailing space", format!("{good} ")),
            ("a trailing newline", format!("{good}\n")),
            ("a trailing tab", format!("{good}\t")),
        ] {
            assert!(
                decode_key(&text).is_err(),
                "{what}: the key reader accepted it"
            );
        }
        assert!(
            decode_key(&good).is_ok(),
            "the same key without whitespace is read"
        );
        assert!(
            parse(&format!("current: {good}")).is_err(),
            "a space after the role colon was accepted"
        );
    }

    #[test]
    fn an_ed25519_minisign_key_is_refused() {
        let minisign = Signer::new().public_key_base64();
        let parsed = parse(&format!("current:{minisign}"));
        assert!(parsed.is_err(), "an Ed25519 minisign key must be refused");
        let why = parsed.err().unwrap_or_default();
        assert!(
            why.contains("not an ML-DSA-87 public key"),
            "the refusal does not say the key is not an ML-DSA-87 public key"
        );
    }

    #[test]
    fn a_malformed_key_fails_the_validator_the_build_script_runs() {
        for bad in [
            "current:not-base64!",
            "current:Zm9vYmFy",
            "current:",
            "current:RWQ=",
        ] {
            let why = parse(bad).expect_err(bad);
            assert!(
                why.contains("not an ML-DSA-87 public key"),
                "{bad}: the refusal does not say the key is not an ML-DSA-87 public key"
            );
        }
    }

    #[test]
    fn a_bad_shape_fails() {
        let good = key();
        assert!(
            parse(&good)
                .expect_err("no role")
                .contains("needs the form")
        );
        assert!(
            parse(&format!("older:{good}"))
                .expect_err("bad role")
                .contains("`current` or `next`")
        );
        assert!(
            parse(&format!("next:{good}"))
                .expect_err("no current")
                .contains("no `current` key")
        );
        assert!(
            parse(&format!("current:{good},current:{}", key()))
                .expect_err("two currents")
                .contains("more than one `current`")
        );
        assert!(
            parse(&format!("current:{good},next:{good}"))
                .expect_err("repeat")
                .contains("repeats")
        );
        assert!(parse(&format!("current:{good},")).is_err());
    }

    #[test]
    fn a_release_build_needs_keys_and_refuses_the_test_feature() {
        let keys = parse(&format!("current:{}", key())).unwrap_or_default();
        assert!(!keys.is_empty(), "an ML-DSA-87 key must parse to one entry");
        assert!(check_release(true, false, &keys).is_ok());
        assert!(
            check_release(true, false, &[])
                .expect_err("empty list")
                .contains("needs trusted keys")
        );
        assert!(
            check_release(true, true, &keys)
                .expect_err("test keys")
                .contains("`test-keys`")
        );
        // Other profiles build without keys and may use the feature.
        assert!(check_release(false, false, &[]).is_ok());
        assert!(check_release(false, true, &keys).is_ok());
    }

    #[test]
    fn the_generated_source_names_each_key() {
        let current = key();
        let parsed = parse(&format!("current:{current}")).unwrap_or_default();
        assert!(
            !parsed.is_empty(),
            "an ML-DSA-87 key must parse to one entry"
        );
        let source = render(&parsed);
        assert!(source.contains("TRUSTED_KEYS"));
        assert!(source.contains(&format!("(\"current\", \"{current}\")")));
        assert!(render(&[]).contains("&[\n];"));
    }
}
