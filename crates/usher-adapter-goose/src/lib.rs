//! The goose adapter (AD-6, Story 1.11): goose has no view that says where a setting came
//! from, so this crate rebuilds its settings map from the config files and the environment.

#![forbid(unsafe_code)]

mod read;
mod yaml;

pub use read::{GooseEnvironment, map_goose};

/// The harness id.
pub const HARNESS: &str = "goose";
