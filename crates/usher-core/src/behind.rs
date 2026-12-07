//! The behind-check of `usher tools` (story 2.1, part 2): ask the owning installer
//! which tools are outdated and say whether each installed copy is behind.
//!
//! Operator ruling I-1094: usher runs `brew outdated --json` and `mise outdated --json`,
//! the installer makes its own network calls, and both are delegated runs under AD-15.
//! Usher sends nothing itself. The check has its own off switch: a config key, with an
//! environment variable that overrides it, and no command-line flag.
//!
//! This is the Red Gate stub. It has the API the tests call and gives wrong answers on
//! purpose, so each test fails on its assertion and not on a build error.

use crate::{Installer, Recorded, ToolRow, Verdict};

/// The config key that turns the behind-check on or off.
pub const BEHIND_CHECK_KEY: &str = "stub";

/// The environment variable that overrides the config key.
pub const BEHIND_CHECK_ENV: &str = "stub";

/// Whether the behind-check may run an installer at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckSwitch {
    /// Run each installer's outdated query.
    On,
    /// Run nothing; every answer reads unknown.
    Off,
}

/// Reads the switch from the config value and the environment value, each as found.
///
/// A text that is neither `on` nor `off` is an error that names the text.
pub fn resolve_switch(config: Option<&str>, env: Option<&str>) -> Result<CheckSwitch, String> {
    let _ = (config, env);
    Err("stub".to_string())
}

/// What an installer command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// The exit status.
    pub status: i32,
    /// What it wrote to standard output.
    pub stdout: String,
}

/// The runner port (AD-15) as the behind-check uses it.
pub trait Runner {
    /// Runs one command with the given environment. An error means the command could
    /// not be run at all, and carries the cause.
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String>;
}

/// The environment an installer's outdated query carries.
pub fn outdated_env(installer: Installer) -> &'static [(&'static str, &'static str)] {
    let _ = installer;
    &[("MISE_OFFLINE", "1")]
}

/// Fills in the current version and the verdict of each row, running each installer's
/// outdated query at most once.
pub fn check_rows(
    rows: Vec<(ToolRow, Recorded)>,
    switch: CheckSwitch,
    runner: &dyn Runner,
) -> Vec<ToolRow> {
    let _ = (switch, runner);
    rows.into_iter()
        .map(|(row, _)| ToolRow {
            verdict: Verdict::Current,
            ..row
        })
        .collect()
}
