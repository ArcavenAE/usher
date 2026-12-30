//! Signed knowledge updates (AD-12, FR-31).
//!
//! An update is taken only when, in this order: its ML-DSA-87 signature
//! verifies against a trusted key over the exact bytes received; the bytes
//! parse and pass the structural check; and its sequence number is higher than
//! the one in force. Any failure leaves the knowledge in use unchanged and
//! says why. Nothing here fetches or writes: the caller supplies the bytes.

use fips204::{
    ml_dsa_87,
    traits::{SerDes, Verifier},
};
use usher_core::UsherError;

use crate::build_keys::base64_decode;
use crate::schema::{KnowledgeFile, KnowledgeVersion};
use crate::trust::TrustedKeys;

pub(crate) const STEP: &str = "update harness knowledge";
pub(crate) const SIGNATURE_UTF8_CHECK: &str = "read the signature as UTF-8 text";
pub(crate) const KEEP_SIGNING: &str = "usher keeps using the knowledge it has; obtain the update again, signed with ML-DSA-87 under the context usher-knowledge-v1 by a trusted key";
const KEEP_FILE: &str = "usher keeps using the knowledge it has; publish a corrected knowledge file with a higher sequence number and sign it again";

fn fail(
    check: impl Into<String>,
    status: impl Into<String>,
    next: impl Into<String>,
) -> UsherError {
    UsherError::new(STEP, check, status, next)
}

/// The harness knowledge in force: the embedded file, or the last good update.
#[derive(Debug, Clone)]
pub struct Knowledge {
    current: KnowledgeFile,
}

impl Knowledge {
    /// Starts from the knowledge file built into this release.
    pub fn embedded() -> Result<Self, UsherError> {
        Ok(Self {
            current: KnowledgeFile::embedded()?,
        })
    }

    /// The knowledge in force.
    pub fn current(&self) -> &KnowledgeFile {
        &self.current
    }

    /// Takes `file` as the new knowledge if `signature_file` (an ML-DSA-87
    /// signature file) verifies under `trusted` and its sequence is higher.
    ///
    /// On any error `self` is unchanged. On success returns the new version.
    pub fn update(
        &mut self,
        file: &[u8],
        signature_file: &str,
        trusted: &TrustedKeys,
    ) -> Result<KnowledgeVersion, UsherError> {
        verify_signature(file, signature_file, trusted)?;
        let text = std::str::from_utf8(file)
            .map_err(|why| fail("read the update as UTF-8 text", why.to_string(), KEEP_FILE))?;
        let update = KnowledgeFile::parse(text)?;
        let (new, held) = (
            update.version().sequence(),
            self.current.version().sequence(),
        );
        if new <= held {
            return Err(fail(
                "check the update's sequence number",
                format!("sequence {new} is not higher than {held}, the one in force"),
                KEEP_FILE,
            ));
        }
        let version = update.version();
        self.current = update;
        Ok(version)
    }
}

/// The context string a knowledge signature is made under (FIPS 204 pure mode).
const CONTEXT: &[u8] = b"usher-knowledge-v1";

/// The first line of a signature file.
const SIGNATURE_HEADER: &str = "usher-sig-v1 ML-DSA-87";

/// A signature file read: the key id it names and the raw signature.
struct SignatureFile {
    key_id: String,
    signature: [u8; ml_dsa_87::SIG_LEN],
}

/// Reads a signature file: exactly three lines, each ended by one LF (the last
/// too, with nothing after it and no CR): the header, the key id as 16
/// lowercase hex digits, and the base64 of the 4627-byte signature.
fn read_signature_file(text: &str) -> Result<SignatureFile, String> {
    let body = text
        .strip_suffix('\n')
        .ok_or("it does not end with a newline")?;
    if body.contains('\r') {
        return Err("it has a carriage return".to_string());
    }
    let lines: Vec<&str> = body.split('\n').collect();
    let [header, key_id, signature] = lines[..] else {
        return Err(format!("it has {} lines, not 3", lines.len()));
    };
    if header != SIGNATURE_HEADER {
        return Err(format!("its first line is not `{SIGNATURE_HEADER}`"));
    }
    if key_id.len() != 16
        || !key_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("its key id is not 16 lowercase hex digits".to_string());
    }
    let bytes = base64_decode(signature).ok_or("its signature is not base64")?;
    let signature: [u8; ml_dsa_87::SIG_LEN] = bytes.as_slice().try_into().map_err(|_| {
        format!(
            "its signature is {} bytes, not {}",
            bytes.len(),
            ml_dsa_87::SIG_LEN
        )
    })?;
    Ok(SignatureFile {
        key_id: key_id.to_string(),
        signature,
    })
}

fn verify_signature(
    file: &[u8],
    signature_file: &str,
    trusted: &TrustedKeys,
) -> Result<(), UsherError> {
    const CHECK: &str = "verify the update's ML-DSA-87 signature";
    let signature = read_signature_file(signature_file).map_err(|why| {
        fail(
            CHECK,
            format!("the signature file is not an ML-DSA-87 signature file: {why}"),
            KEEP_SIGNING,
        )
    })?;
    if trusted.is_empty() {
        return Err(fail(
            CHECK,
            "this build trusts no keys",
            "rebuild usher with USHER_TRUSTED_KEYS set, or keep the knowledge built into this release",
        ));
    }
    let Some(trusted_key) = trusted.keys().iter().find(|k| k.id == signature.key_id) else {
        return Err(fail(
            CHECK,
            format!(
                "signed by key {}, which is not in the trusted list",
                signature.key_id
            ),
            KEEP_SIGNING,
        ));
    };
    let role = trusted_key.role;
    let mismatch = || {
        fail(
            CHECK,
            format!("the signature does not match the file under the `{role}` key"),
            KEEP_SIGNING,
        )
    };
    let key = ml_dsa_87::PublicKey::try_from_bytes(trusted_key.key).map_err(|_| mismatch())?;
    if key.verify(file, &signature.signature, CONTEXT) {
        Ok(())
    } else {
        Err(mismatch())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use usher_testkit::{MlDsaSigner, Signer};

    const SEED: &str = include_str!("../knowledge/harness-knowledge.toml");
    const CHECK: &str = "verify the update's ML-DSA-87 signature";
    const NOT_A_SIGNATURE: &str = "not an ML-DSA-87 signature file";

    /// The embedded content with its sequence line set to `sequence`, whatever
    /// number the seed carries.
    fn with_sequence(sequence: u64) -> String {
        let (head, rest) = SEED
            .split_once("\nsequence = ")
            .expect("the seed has a sequence line");
        let (_, tail) = rest.split_once('\n').expect("the sequence line ends");
        format!("{head}\nsequence = {sequence}\n{tail}")
    }

    /// The held file for these tests: the embedded content at sequence 1, so
    /// the update cases keep their numbers when the embedded sequence moves.
    fn held() -> Knowledge {
        Knowledge {
            current: KnowledgeFile::parse(&with_sequence(1)).expect("embedded content"),
        }
    }

    fn sequence(knowledge: &Knowledge) -> u64 {
        knowledge.current().version().sequence()
    }

    fn trusting(current: &MlDsaSigner, next: Option<&MlDsaSigner>) -> TrustedKeys {
        let keys = TrustedKeys::for_tests(
            &current.public_key_base64(),
            next.map(MlDsaSigner::public_key_base64).as_deref(),
        );
        assert!(keys.is_ok(), "an ML-DSA-87 public key must be trusted");
        keys.unwrap_or_default()
    }

    /// Takes the update, which must succeed, and returns the new sequence.
    fn taken(knowledge: &mut Knowledge, file: &str, signature: &str, keys: &TrustedKeys) -> u64 {
        let result = knowledge.update(file.as_bytes(), signature, keys);
        assert!(result.is_ok(), "a valid signed update is taken");
        sequence(knowledge)
    }

    /// Refuses the update, which must fail, leaves the knowledge at sequence 1,
    /// and returns the error.
    fn refused(
        knowledge: &mut Knowledge,
        file: &[u8],
        signature: &str,
        keys: &TrustedKeys,
    ) -> UsherError {
        let result = knowledge.update(file, signature, keys);
        let err = result.expect_err("the update must be refused");
        assert_eq!(sequence(knowledge), 1, "the old knowledge stays");
        assert!(!err.next_action().is_empty());
        err
    }

    /// Checks the refusal's status holds `needle`. The failure text names only
    /// `what`, never the status, which can carry a key id.
    fn says(err: &UsherError, needle: &str, what: &str) {
        assert!(
            err.status().contains(needle),
            "the refusal does not say: {what}"
        );
    }

    #[test]
    fn a_valid_update_is_taken_and_its_version_reported() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let mut knowledge = held();
        let version = knowledge
            .update(
                file.as_bytes(),
                &signer.sign(file.as_bytes()),
                &trusting(&signer, None),
            )
            .expect("accepted");
        assert_eq!(version.to_string(), "knowledge v2 (schema 6)");
        assert_eq!(sequence(&knowledge), 2);
    }

    #[test]
    fn a_list_read_the_way_the_build_script_writes_it_accepts_an_update() {
        let (current, next) = (MlDsaSigner::new(), MlDsaSigner::new());
        let (current_key, next_key) = (current.public_key_base64(), next.public_key_base64());
        let trusted = TrustedKeys::from_pairs(&[("current", &current_key), ("next", &next_key)]);
        assert!(trusted.is_ok(), "ML-DSA-87 pairs are read");
        let trusted = trusted.unwrap_or_default();
        let file = with_sequence(2);
        let mut knowledge = held();
        let signature = current.sign(file.as_bytes());
        assert_eq!(taken(&mut knowledge, &file, &signature, &trusted), 2);
    }

    #[test]
    fn a_next_key_signature_is_accepted() {
        let (current, next) = (MlDsaSigner::new(), MlDsaSigner::new());
        let file = with_sequence(2);
        let mut knowledge = held();
        let signature = next.sign(file.as_bytes());
        let keys = trusting(&current, Some(&next));
        assert_eq!(taken(&mut knowledge, &file, &signature, &keys), 2);
    }

    #[test]
    fn a_changed_byte_is_rejected_and_the_old_knowledge_stays() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let signature = signer.sign(file.as_bytes());
        let tampered = file.replace("goose", "g00se");
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            tampered.as_bytes(),
            &signature,
            &trusting(&signer, None),
        );
        assert_eq!(err.check(), CHECK);
        says(&err, "does not match", "the signature does not match");
    }

    #[test]
    fn a_signature_under_another_context_is_rejected() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let keys = trusting(&signer, None);
        for context in ["usher-knowledge-v2", "usher-knowledge", ""] {
            let signature = signer.sign_with_context(file.as_bytes(), context);
            let mut knowledge = held();
            let err = refused(&mut knowledge, file.as_bytes(), &signature, &keys);
            assert_eq!(err.check(), CHECK, "context `{context}`");
            says(
                &err,
                "does not match",
                &format!("a mismatch under context `{context}`"),
            );
        }
    }

    #[test]
    fn a_key_outside_the_list_is_rejected_and_named() {
        let (trusted, stranger) = (MlDsaSigner::new(), MlDsaSigner::new());
        let file = with_sequence(2);
        let signature = stranger.sign(file.as_bytes());
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &signature,
            &trusting(&trusted, None),
        );
        says(
            &err,
            "not in the trusted list",
            "the key is not in the trusted list",
        );
        says(&err, &stranger.key_id_hex(), "the stranger key id");
    }

    #[test]
    fn a_dropped_key_is_revoked() {
        let (old, current) = (MlDsaSigner::new(), MlDsaSigner::new());
        let file = with_sequence(2);
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &old.sign(file.as_bytes()),
            &trusting(&current, None),
        );
        says(
            &err,
            "not in the trusted list",
            "the key is not in the trusted list",
        );
    }

    #[test]
    fn an_equal_or_lower_sequence_is_rejected() {
        let signer = MlDsaSigner::new();
        let trusted = trusting(&signer, None);
        let mut knowledge = held();
        let three = with_sequence(3);
        assert_eq!(
            taken(
                &mut knowledge,
                &three,
                &signer.sign(three.as_bytes()),
                &trusted
            ),
            3
        );
        for sequence_number in [3, 2] {
            let file = with_sequence(sequence_number);
            let err = knowledge
                .update(file.as_bytes(), &signer.sign(file.as_bytes()), &trusted)
                .expect_err("not higher");
            assert_eq!(err.check(), "check the update's sequence number");
            says(
                &err,
                &format!("sequence {sequence_number} is not higher than 3"),
                "the sequence is not higher",
            );
            assert_eq!(sequence(&knowledge), 3);
        }
    }

    #[test]
    fn a_signed_file_that_breaks_the_schema_is_rejected() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2).replace(
            "reference = { kind = \"vendor-docs\", locator = \"https://code.claude.com/docs/en/env-vars\" }\n",
            "",
        );
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &signer.sign(file.as_bytes()),
            &trusting(&signer, None),
        );
        assert_ne!(err.check(), CHECK);
        assert!(
            err.check().contains("claude-code.config-dir-variable"),
            "the check does not name the item"
        );
    }

    #[test]
    fn unsigned_garbage_reports_the_signature_not_a_parse_error() {
        let signer = MlDsaSigner::new();
        let garbage = b"\xff\xfe not toml [[[";
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            garbage,
            &signer.sign(b"something else"),
            &trusting(&signer, None),
        );
        assert_eq!(err.check(), CHECK);
    }

    #[test]
    fn a_minisign_signature_file_is_rejected() {
        let ml_dsa = MlDsaSigner::new();
        let file = with_sequence(2);
        let minisign = Signer::new().sign(file.as_bytes(), "sequence 2");
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &minisign,
            &trusting(&ml_dsa, None),
        );
        says(&err, NOT_A_SIGNATURE, "not an ML-DSA-87 signature file");
    }

    #[test]
    fn a_malformed_signature_is_rejected() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let keys = trusting(&signer, None);
        let id = signer.key_id_hex();
        let raw = signer.sign_raw(file.as_bytes(), "usher-knowledge-v1");
        let good = signer.signature_file(&id, &raw);
        let lines: Vec<&str> = good.lines().collect();
        let (algorithm, body) = (lines[0], lines[2]);
        let short = signer.signature_file(&id, &raw[..raw.len() - 1]);
        let long = signer.signature_file(&id, &[raw.clone(), vec![0]].concat());
        let cases = [
            ("empty", String::new()),
            ("prose", "not a signature".to_string()),
            (
                "wrong algorithm line",
                format!("usher-sig-v1 ML-DSA-65\n{id}\n{body}\n"),
            ),
            (
                "wrong version",
                format!("usher-sig-v2 ML-DSA-87\n{id}\n{body}\n"),
            ),
            ("two lines", format!("{algorithm}\n{body}\n")),
            ("four lines", format!("{good}extra\n")),
            (
                "key id too short",
                format!("{algorithm}\n{}\n{body}\n", &id[..14]),
            ),
            (
                "key id not hex",
                format!("{algorithm}\n{}\n{body}\n", "zz".repeat(8)),
            ),
            (
                "signature not base64",
                format!("{algorithm}\n{id}\nnot*base64!\n"),
            ),
            ("signature one byte short", short),
            ("signature one byte long", long),
        ];
        for (what, bad) in cases {
            let mut knowledge = held();
            let err = refused(&mut knowledge, file.as_bytes(), &bad, &keys);
            says(&err, NOT_A_SIGNATURE, what);
        }
    }

    #[test]
    fn the_key_id_line_decides_which_key_the_signature_is_read_under() {
        let (current, next, stranger) =
            (MlDsaSigner::new(), MlDsaSigner::new(), MlDsaSigner::new());
        let file = with_sequence(2);
        let keys = trusting(&current, Some(&next));
        let raw = current.sign_raw(file.as_bytes(), "usher-knowledge-v1");
        // The current key signed, but the id line names the other trusted key.
        let names_next = current.signature_file(&next.key_id_hex(), &raw);
        let mut knowledge = held();
        let err = refused(&mut knowledge, file.as_bytes(), &names_next, &keys);
        says(&err, "does not match", "the signature does not match");
        // The id line names a key that is not trusted at all.
        let names_stranger = current.signature_file(&stranger.key_id_hex(), &raw);
        let mut knowledge = held();
        let err = refused(&mut knowledge, file.as_bytes(), &names_stranger, &keys);
        says(
            &err,
            "not in the trusted list",
            "the key is not in the trusted list",
        );
        says(&err, &stranger.key_id_hex(), "the stranger key id");
    }

    #[test]
    fn an_uppercase_key_id_is_refused() {
        // Fixed seed whose key id has an a-f digit, so uppercasing changes it. A
        // random signer has an all-digit id about once in 1845 runs.
        let seed = [0u8; 32];
        let signer = MlDsaSigner::from_seed(seed);
        let file = with_sequence(2);
        let raw = signer.sign_raw(file.as_bytes(), "usher-knowledge-v1");
        let id = signer.key_id_hex();
        assert!(
            id.to_uppercase() != id,
            "the key id has no a-f digit, so uppercasing it changes nothing"
        );
        let upper = signer.signature_file(&id.to_uppercase(), &raw);
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &upper,
            &trusting(&signer, None),
        );
        says(&err, NOT_A_SIGNATURE, "not an ML-DSA-87 signature file");
    }

    /// The pinned byte form: three lines, each ended by one LF (0x0A), the last
    /// included, and nothing after it. A CR, a missing final LF or any extra
    /// blank line makes the file malformed.
    #[test]
    fn the_signature_file_is_three_lf_lines_with_one_final_newline() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let keys = trusting(&signer, None);
        let canonical = signer.sign(file.as_bytes());
        assert!(canonical.ends_with('\n') && !canonical.contains('\r'));
        let mut knowledge = held();
        assert_eq!(taken(&mut knowledge, &file, &canonical, &keys), 2);
        let without_final = canonical.trim_end_matches('\n').to_string();
        let crlf = canonical.replace('\n', "\r\n");
        // Each case names the phrase the refusal must carry, so a CR is refused
        // by the CR check itself and not merely by a later line check.
        let cases = [
            (
                "no final newline",
                without_final,
                "does not end with a newline",
            ),
            ("CRLF line ends", crlf, "carriage return"),
            (
                "a CR before the last newline only",
                format!("{}\r\n", canonical.trim_end_matches('\n')),
                "carriage return",
            ),
            (
                "a blank line at the end",
                format!("{canonical}\n"),
                "4 lines, not 3",
            ),
            (
                "a blank line at the start",
                format!("\n{canonical}"),
                "4 lines, not 3",
            ),
        ];
        for (what, bad, phrase) in cases {
            let mut knowledge = held();
            let err = refused(&mut knowledge, file.as_bytes(), &bad, &keys);
            says(&err, NOT_A_SIGNATURE, what);
            says(&err, phrase, what);
        }
    }

    #[test]
    fn a_signature_line_with_surrounding_whitespace_is_refused() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let keys = trusting(&signer, None);
        let canonical = signer.sign(file.as_bytes());
        let lines: Vec<&str> = canonical.lines().collect();
        let (header, id, body) = (lines[0], lines[1], lines[2]);
        let cases = [
            (
                "a space before the signature",
                format!("{header}\n{id}\n {body}\n"),
            ),
            (
                "a space after the signature",
                format!("{header}\n{id}\n{body} \n"),
            ),
            (
                "a tab after the signature",
                format!("{header}\n{id}\n{body}\t\n"),
            ),
            (
                "a space before the key id",
                format!("{header}\n {id}\n{body}\n"),
            ),
            (
                "a space after the key id",
                format!("{header}\n{id} \n{body}\n"),
            ),
            (
                "a space after the header",
                format!("{header} \n{id}\n{body}\n"),
            ),
        ];
        for (what, bad) in cases {
            let mut knowledge = held();
            let err = refused(&mut knowledge, file.as_bytes(), &bad, &keys);
            assert!(
                err.status().contains(NOT_A_SIGNATURE),
                "{what}: the file was not refused as a malformed signature file"
            );
        }
    }

    #[test]
    fn a_build_with_no_trusted_keys_accepts_nothing() {
        let signer = MlDsaSigner::new();
        let file = with_sequence(2);
        let mut knowledge = held();
        let err = refused(
            &mut knowledge,
            file.as_bytes(),
            &signer.sign(file.as_bytes()),
            &TrustedKeys::default(),
        );
        assert_eq!(err.status(), "this build trusts no keys");
        assert!(err.next_action().contains("USHER_TRUSTED_KEYS"));
    }
}
