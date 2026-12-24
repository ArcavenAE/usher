//! Story 1.10, part B: the reduced copy of the codex home and the app-server read.

use std::path::{Path, PathBuf};

use serde_json::Value;
use usher_core::{AppServer, LoadedSkill, SettingsMap, TrustReading, UsherError};
use usher_knowledge::KnowledgeFile;

/// A config file with every value that can carry a secret replaced.
#[derive(Debug)]
pub struct ReducedConfig {
    /// The file to give codex.
    pub text: String,
    /// The keys whose values codex was not given.
    pub left_out: Vec<String>,
}

/// What one codex map is read from.
#[derive(Debug)]
pub struct CodexRead<'a> {
    /// The installed codex version.
    pub harness_version: &'a str,
    /// The real codex home.
    pub codex_home: &'a Path,
    /// The directory to map.
    pub directory: &'a Path,
    /// Its repository root, when it has one.
    pub repo: Option<PathBuf>,
    /// Where the copy is made and removed.
    pub state_dir: &'a Path,
}

/// Replaces every value that can carry a secret and drops the telemetry table.
pub fn reduce_config(_text: &str) -> Result<ReducedConfig, UsherError> {
    Ok(ReducedConfig {
        text: String::new(),
        left_out: Vec::new(),
    })
}

/// Maps one directory through codex's own app server, run against a reduced copy.
pub fn map_codex(
    _knowledge: &KnowledgeFile,
    _server: &dyn AppServer,
    _read: &CodexRead<'_>,
) -> Result<SettingsMap, UsherError> {
    Err(UsherError::new("map codex", "not implemented", "-", "-"))
}

/// The trust state of `root` from the reply's user layer, by the trust key only.
pub fn read_trust(
    _knowledge: &KnowledgeFile,
    _harness_version: &str,
    _result: &Value,
    _root: &Path,
) -> Option<TrustReading> {
    None
}

/// The skills of a `skills/list` result that sit in the repository.
pub fn project_skills(_result: &Value, _repo: &Path) -> Vec<LoadedSkill> {
    Vec::new()
}
