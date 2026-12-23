//! A throwaway ML-DSA-87 signer for tests (I-1273).
//!
//! Every [`MlDsaSigner`] is a fresh key pair made at run time from a seed that
//! comes from std, so no key, public or private, is stored in the repo. It
//! writes what the verifier reads: the public key as a DER SubjectPublicKeyInfo
//! in base64 (the form `USHER_TRUSTED_KEYS` carries), and a three-line
//! signature file (`usher-sig-v1 ML-DSA-87`, the key id, the base64 signature).
//! Signing is pure ML-DSA (FIPS 204) with a context string, so a test can also
//! sign under the wrong context.
//!
//! The signing code lives here and only here: the guard script keeps the
//! `ml-dsa` crate out of every shipping crate.

use ml_dsa::{Keypair, MlDsa87, Seed, SigningKey};
use sha3::{Digest, Sha3_256};

use crate::signer::{base64, fresh_bytes};

/// The context string the verifier checks.
pub const CONTEXT: &str = "usher-knowledge-v1";

/// The 22-byte DER prefix of an ML-DSA-87 SubjectPublicKeyInfo: a SEQUENCE of
/// 2614 bytes, the algorithm identifier with OID 2.16.840.1.101.3.4.3.19, and a
/// BIT STRING holding the 2592-byte public key.
pub const SPKI_PREFIX: [u8; 22] = [
    0x30, 0x82, 0x0a, 0x32, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03,
    0x13, 0x03, 0x82, 0x0a, 0x21, 0x00,
];

/// A throwaway ML-DSA-87 key pair.
pub struct MlDsaSigner {
    signing: SigningKey<MlDsa87>,
}

impl Default for MlDsaSigner {
    fn default() -> Self {
        Self::new()
    }
}

impl MlDsaSigner {
    /// Makes a new key pair from a fresh seed.
    pub fn new() -> Self {
        Self::from_seed(fresh_bytes::<32>())
    }

    /// Makes the key pair for `seed`, so a test can pin a known answer.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::<MlDsa87>::from_seed(&Seed::from(seed)),
        }
    }

    /// The 2592-byte FIPS 204 encoded public key.
    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.signing.verifying_key().encode().as_slice().to_vec()
    }

    /// The 2614 bytes `openssl pkey -pubout -outform DER` writes: the SPKI
    /// prefix, then the public key.
    pub fn public_key_der(&self) -> Vec<u8> {
        let mut der = SPKI_PREFIX.to_vec();
        der.extend_from_slice(&self.public_key_bytes());
        der
    }

    /// The public key as `USHER_TRUSTED_KEYS` carries it: base64 of the DER.
    pub fn public_key_base64(&self) -> String {
        base64(&self.public_key_der())
    }

    /// The key id: the first 8 bytes of SHA3-256 over the 2592-byte public
    /// key, as 16 lowercase hex digits.
    pub fn key_id_hex(&self) -> String {
        let digest = Sha3_256::digest(self.public_key_bytes());
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The raw 4627-byte signature over `message` under `context`.
    pub fn sign_raw(&self, message: &[u8], context: &str) -> Vec<u8> {
        self.signing
            .expanded_key()
            .sign_deterministic(message, context.as_bytes())
            .expect("the context is short enough")
            .encode()
            .as_slice()
            .to_vec()
    }

    /// A signature file over `message` under the context the verifier checks.
    pub fn sign(&self, message: &[u8]) -> String {
        self.sign_with_context(message, CONTEXT)
    }

    /// A signature file over `message` under another context.
    pub fn sign_with_context(&self, message: &[u8], context: &str) -> String {
        self.signature_file(&self.key_id_hex(), &self.sign_raw(message, context))
    }

    /// Writes the three-line signature file for a key id and raw signature.
    pub fn signature_file(&self, key_id: &str, signature: &[u8]) -> String {
        format!("usher-sig-v1 ML-DSA-87\n{key_id}\n{}\n", base64(signature))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_signers_differ() {
        assert_ne!(
            MlDsaSigner::new().public_key_base64(),
            MlDsaSigner::new().public_key_base64()
        );
    }

    #[test]
    fn a_public_key_is_2614_der_bytes_of_base64() {
        let signer = MlDsaSigner::new();
        assert_eq!(signer.public_key_bytes().len(), 2592);
        assert_eq!(signer.public_key_der().len(), 2614);
        assert_eq!(signer.public_key_base64().len(), 3488);
        assert_eq!(signer.public_key_der()[..22], SPKI_PREFIX);
    }

    #[test]
    fn a_signature_is_4627_bytes_and_verifies_under_its_context_only() {
        let signer = MlDsaSigner::new();
        let verifying = signer.signing.verifying_key();
        let raw = signer.sign_raw(b"hello", CONTEXT);
        assert_eq!(raw.len(), 4627);
        let decoded =
            ml_dsa::Signature::<MlDsa87>::decode(&raw.as_slice().try_into().expect("4627 bytes"))
                .expect("a well-formed signature");
        assert!(verifying.verify_with_context(b"hello", CONTEXT.as_bytes(), &decoded));
        assert!(!verifying.verify_with_context(b"hello", b"other", &decoded));
        assert!(!verifying.verify_with_context(b"hellp", CONTEXT.as_bytes(), &decoded));
    }

    #[test]
    fn a_key_id_is_sixteen_lowercase_hex_digits_of_sha3_256() {
        let id = MlDsaSigner::from_seed([0; 32]).key_id_hex();
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(id, KNOWN_ID_FOR_ZERO_SEED);
    }

    #[test]
    fn a_signature_file_has_the_three_lines() {
        let file = MlDsaSigner::new().sign(b"hello");
        let lines: Vec<&str> = file.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "usher-sig-v1 ML-DSA-87");
        assert_eq!(lines[1].len(), 16);
        assert_eq!(lines[2].len(), 6172);
    }

    /// First 8 bytes of SHA3-256 over the public key made from the all-zero
    /// seed, computed outside this crate with Python's hashlib.
    const KNOWN_ID_FOR_ZERO_SEED: &str = "7c85a243530be895";
}
