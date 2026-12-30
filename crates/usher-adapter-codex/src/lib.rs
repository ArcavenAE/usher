//! The codex adapter (AD-6, Story 1.10): codex reports its own resolved view through the
//! app-server's `config/read`, and that view is the source. This crate reads the reply; it
//! starts no process.

#![forbid(unsafe_code)]

mod read;
mod session;

pub use read::{map_config_read, map_config_read_required};
pub use session::{CodexRead, ReducedConfig, map_codex, project_skills, read_trust, reduce_config};

/// The harness id.
pub const HARNESS: &str = "codex";
