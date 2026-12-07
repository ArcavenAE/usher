//! The one real [`Runner`] (AD-15, option A of the runner placement ruling): the only
//! crate that starts a process.
//!
//! It refuses any command outside the allowed invocations before it spawns, starts the
//! child without a shell, and hands the child a cleared environment plus a named
//! allowlist and the pairs the caller passes.
//!
//! This is the Red Gate stub. It has the API the tests call and gives wrong answers on
//! purpose, so each test fails on its assertion and not on a build error.

#![forbid(unsafe_code)]

use usher_core::{RunOutput, Runner};

/// The names copied from the inherited environment into a child. Nothing else is.
pub const ENV_ALLOWLIST: &[&str] = &[];

/// Whether `argv` is one of the commands usher may run.
pub fn is_allowed(argv: &[&str]) -> bool {
    let _ = argv;
    true
}

/// Runs allowed commands as child processes.
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    parent: Vec<(String, String)>,
}

impl ProcessRunner {
    /// A runner that copies the allowlisted names out of `parent`, the environment the
    /// caller names as inherited.
    pub fn with_parent_environment(parent: Vec<(String, String)>) -> Self {
        Self { parent }
    }

    /// A runner whose inherited environment is this process's own.
    pub fn from_process_environment() -> Self {
        Self::with_parent_environment(Vec::new())
    }
}

impl Runner for ProcessRunner {
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String> {
        let _ = (&self.parent, argv, env);
        Ok(RunOutput {
            status: 0,
            stdout: String::new(),
        })
    }
}
