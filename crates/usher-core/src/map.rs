//! The settings-map port (AD-6, Story 1.6): what an adapter says about the value in
//! effect for each setting a harness reads, which layer and file it came from, and why.
//!
//! Types only. Adapters implement [`SettingsMapper`] over a [`SourceListing`] and the
//! files it names. Values appear only for keys knowledge marks readable and not
//! sensitive (AD-8).

use std::path::PathBuf;

use crate::{LaunchContext, SourceListing, UsherError};

/// How a reading was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadingMethod {
    /// Usher rebuilt it from the files and the knowledge file.
    Rebuilt,
    /// The harness reported it.
    HarnessReported,
}

impl ReadingMethod {
    /// The stored token.
    pub fn token(self) -> &'static str {
        match self {
            ReadingMethod::Rebuilt => "rebuilt",
            ReadingMethod::HarnessReported => "harness-reported",
        }
    }
}

/// What the map says about one reading. The tokens are the stored ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadingStatus {
    /// This layer's value, or this list entry, applies.
    InEffect,
    /// A scalar set here is outranked by a higher layer that sets the key.
    Shadowed,
    /// The harness does not read this key from this layer.
    Unread,
    /// Own rule, no cited scope, or an undecidable first-wins.
    NotDecided,
    /// The key's override variable is present.
    OverriddenByEnvironment,
    /// The key is not marked readable, or is sensitive.
    ValueNotRead,
    /// The source could not be placed or read.
    NotChecked,
    /// The version is unknown or the file did not parse.
    Unknown,
}

impl ReadingStatus {
    /// The stored token.
    pub fn token(self) -> &'static str {
        match self {
            ReadingStatus::InEffect => "in_effect",
            ReadingStatus::Shadowed => "shadowed",
            ReadingStatus::Unread => "unread",
            ReadingStatus::NotDecided => "not_decided",
            ReadingStatus::OverriddenByEnvironment => "overridden_by_environment",
            ReadingStatus::ValueNotRead => "value_not_read",
            ReadingStatus::NotChecked => "not_checked",
            ReadingStatus::Unknown => "unknown",
        }
    }

    /// The words the map prints for the status.
    pub fn display(self) -> &'static str {
        match self {
            ReadingStatus::InEffect => "in effect",
            ReadingStatus::Shadowed => "shadowed",
            ReadingStatus::Unread => "unread",
            ReadingStatus::NotDecided => "not decided",
            ReadingStatus::OverriddenByEnvironment => "overridden by environment",
            ReadingStatus::ValueNotRead => "value not read",
            ReadingStatus::NotChecked => "not checked",
            ReadingStatus::Unknown => "unknown",
        }
    }
}

/// One reading: one key (or one list entry) in one layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingReading {
    /// The key path, dotted.
    pub key: String,
    /// The layer, as knowledge names it.
    pub layer: String,
    /// The file the reading came from.
    pub source_path: PathBuf,
    /// How it was obtained.
    pub method: ReadingMethod,
    /// What the map says about it.
    pub status: ReadingStatus,
    /// The entry's position in its layer's array, for a list key.
    pub entry_index: Option<u32>,
    /// The value as typed JSON, only for a readable key that is not sensitive.
    pub value: Option<serde_json::Value>,
    /// The reason or the cross-reference the status rests on.
    pub note: Option<String>,
}

/// A layer whose file took no part in deciding values, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLayer {
    /// The layer, as knowledge names it.
    pub layer: String,
    /// The reasons knowledge states, and that the harness gave none.
    pub reason: String,
}

/// Something the map does not observe, which the reader names so the output can say so.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotObserved {
    /// The harness's requirements were not read, so limits on values are not known.
    RequirementsNotRead(String),
    /// A requirement forces plugins on, so the harness may have dialled out at start.
    PluginsForcedByRequirement,
    /// codex was not started, for this reason.
    CodexNotRun(String),
    /// Managed config and requirements delivered by a vendor's cloud need a sign-in.
    CloudManagedConfig,
    /// The harness did not say which skills it loads; the reason names the request.
    SkillsNotRead(String),
    /// Command-line settings and flags at launch.
    CommandLine,
    /// What the harness sets on its own for the named setting when no file or variable
    /// states it: its built-in default, or entries it adds itself.
    DefaultNotRead(String),
    /// The values of the settings `env` object.
    EnvValues,
    /// Managed values held server-side, which may differ from the cache.
    ServerManagedValues,
    /// An organization default model that can win over the user, project and local layers.
    OrganizationDefaultModel,
    /// The harness's built-in auto mode classifier rules.
    BuiltInClassifierRules,
    /// A layer that is not in the settings stack, by name.
    LayerMissingFromStack(String),
    /// A settings file that could not be read, with why. The reason never quotes the
    /// file's bytes.
    FileNotRead {
        /// The layer the file belongs to.
        layer: String,
        /// The file.
        path: PathBuf,
        /// Why it was not read, such as `is not a JSON object`.
        reason: String,
    },
}

/// Everything one adapter decided for one environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsMap {
    /// The harness id.
    pub harness: String,
    /// The harness version the readings assume, or `None` when it is not known.
    pub harness_version: Option<String>,
    /// Every reading, by key, then layer from highest to lowest, then entry.
    pub readings: Vec<SettingReading>,
    /// Layers that took no part in deciding values.
    pub skipped_layers: Vec<SkippedLayer>,
    /// What the map does not observe, for the items that apply to this environment.
    pub not_observed: Vec<NotObserved>,
    /// Whether the harness trusts the directory's repository root, when usher read it.
    pub trust: Option<TrustReading>,
    /// Project skills the harness says it loads.
    pub loaded_skills: Vec<LoadedSkill>,
}

/// What a harness's own trust record says about one repository root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrustState {
    /// The record says the root is trusted.
    Trusted,
    /// The record says it is not.
    NotTrusted,
    /// There is no record for this root.
    NotRecorded,
    /// Usher could not read or confirm the record; the note says why.
    NotChecked,
}

/// The trust reading for one repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustReading {
    /// The repository root.
    pub root: PathBuf,
    /// What the record says.
    pub state: TrustState,
    /// The file that holds the record.
    pub source_path: PathBuf,
    /// Why, or how far the answer goes.
    pub note: Option<String>,
}

/// One skill a harness says it loads, as metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSkill {
    /// The skill's name.
    pub name: String,
    /// Its file.
    pub path: PathBuf,
    /// The harness's word for where it comes from.
    pub scope: String,
    /// Whether the harness has it enabled, when usher gave it the user's switches.
    pub enabled: Option<bool>,
}

/// The port an adapter implements to map its settings.
pub trait SettingsMapper {
    /// Maps the settings of one launch context over the listing found for it.
    fn map_settings(
        &self,
        listing: &SourceListing,
        context: &LaunchContext,
    ) -> Result<SettingsMap, UsherError>;
}

/// The port for one exchange with a harness's app server over standard input and output.
pub trait AppServer {
    /// Sends `requests` in order after the handshake and returns each result or error.
    /// The child gets `PATH` and `env` only, and is stopped at `deadline`.
    fn exchange(
        &self,
        env: &[(&str, &str)],
        requests: &[(&str, serde_json::Value)],
        deadline: std::time::Duration,
    ) -> Result<Vec<Result<serde_json::Value, String>>, String>;
}
