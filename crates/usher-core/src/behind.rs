//! The behind-check of `usher tools` (story 2.1, part 2): ask a source for a tool's
//! current version and say whether the installed copy is behind.
//!
//! This is the Red Gate stub. It has the API the tests call, and it returns every row
//! marked current, which is wrong on purpose, so each test fails on its assertion and not
//! on a build error.

use crate::{Installer, Recorded, ToolRow, Verdict};

/// Whether the behind-check may ask a source at all. The check has its own off switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckSwitch {
    /// Ask each source.
    On,
    /// Ask no source; every answer reads unknown.
    Off,
}

/// Why a source gave no version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// The source could not be reached, or answered nothing usable.
    Unreachable(String),
    /// A command the source needs ran and failed.
    CommandFailed {
        /// The command line, as run.
        command: String,
        /// Its exit status.
        status: i32,
    },
}

/// Where a tool's current version comes from.
pub trait CurrentSource {
    /// The current version of one recorded package, as the source states it.
    fn current_version(&self, recorded: Recorded) -> Result<String, SourceError>;
}

/// Fills in the current version and the verdict of one row.
pub fn check_row(
    row: ToolRow,
    recorded: Recorded,
    switch: CheckSwitch,
    source: &dyn CurrentSource,
) -> ToolRow {
    let _ = (recorded, switch, source, Installer::Brew);
    ToolRow {
        verdict: Verdict::Current,
        ..row
    }
}
