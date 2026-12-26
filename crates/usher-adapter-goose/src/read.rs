//! The reader. This is a stub: it reads nothing yet.

use std::{collections::BTreeMap, path::PathBuf};

use usher_core::{SettingsMap, UsherError};
use usher_knowledge::KnowledgeFile;

use crate::HARNESS;

/// The environment being mapped.
#[derive(Clone, Default)]
pub struct GooseEnvironment {
    /// The variables goose would be started with, `HOME` included.
    pub variables: BTreeMap<String, String>,
    /// The system config file.
    pub system_file: PathBuf,
}

/// Rebuilds the settings map goose would load in `environment`.
///
/// # Errors
///
/// Nothing yet.
pub fn map_goose(
    _knowledge: &KnowledgeFile,
    _harness_version: &str,
    _environment: &GooseEnvironment,
) -> Result<SettingsMap, UsherError> {
    Ok(SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: None,
        readings: Vec::new(),
        skipped_layers: Vec::new(),
        not_observed: Vec::new(),
        trust: None,
        loaded_skills: Vec::new(),
    })
}
