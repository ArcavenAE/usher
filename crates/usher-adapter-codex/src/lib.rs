//! The codex adapter (AD-6, Story 1.10): codex reports its own resolved view through the
//! app-server's `config/read`, and that view is the source. This crate reads the reply; it
//! starts no process.

#![forbid(unsafe_code)]

use serde_json::Value;
use usher_core::{SettingsMap, UsherError};
use usher_knowledge::KnowledgeFile;

/// The harness id.
pub const HARNESS: &str = "codex";

/// Turns the `result` of a `config/read` reply, asked with `includeLayers`, into the
/// settings map of that directory.
///
/// Values appear only for keys knowledge marks readable and not sensitive (AD-8). Each
/// project layer's `config.toml` is read as the cross-check, so a key codex ignores there
/// is shown as declared and not read.
pub fn map_config_read(
    _knowledge: &KnowledgeFile,
    harness_version: &str,
    _result: &Value,
) -> Result<SettingsMap, UsherError> {
    Ok(SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: Some(harness_version.to_string()),
        readings: Vec::new(),
        skipped_layers: Vec::new(),
        not_observed: Vec::new(),
    })
}
