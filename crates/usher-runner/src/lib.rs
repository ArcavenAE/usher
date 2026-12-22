//! The one real [`Runner`] (AD-15, option A of the runner placement ruling): the only
//! crate that starts a process.
//!
//! It refuses any command outside the allowed invocations before it spawns, starts the
//! child without a shell, and hands the child a cleared environment plus a named
//! allowlist and the pairs the caller passes.

#![forbid(unsafe_code)]
// This crate is the one place that may name `std::process::Command`: the workspace
// clippy.toml refuses that type everywhere else. The named exceptions (a probe child in
// usher-probes and the test support in usher-testkit) carry their own allows.
#![allow(
    clippy::disallowed_types,
    reason = "usher-runner is the one production spawner"
)]

use std::{
    process::{Command, Stdio},
    time::Duration,
};

use usher_core::{RunOutput, Runner, allowed_invocations};

/// The names copied from the inherited environment into a child. Nothing else is.
///
/// Each name is here for a stated reason, and none is a credential:
/// - `HOME`: brew and mise read their per-user configuration and caches under it.
/// - `PATH`: the child finds its own tools (brew calls curl and git, mise calls its
///   plugins) and the runner finds `brew` and `mise` on it.
/// - `TMPDIR`: both tools write scratch files, and a scratch home redirects them.
/// - `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`: mise reads its cache,
///   configuration and data from these when they are set.
/// - `XDG_STATE_HOME`: the `tools` verb falls back to it for mise's state directory
///   (`usher-core/src/tools.rs`, the `mise_state` lookup).
/// - `HOMEBREW_REPOSITORY`, `HOMEBREW_PREFIX`: the `tools` verb finds brew from them
///   (`tools.rs`, `brew_paths`), so the child must find the same brew.
/// - `HOMEBREW_CACHE`: the brew cache directory the check reads (`tools.rs`, `brew_paths`).
/// - `MISE_DATA_DIR`, `MISE_CACHE_DIR`, `MISE_STATE_DIR`: mise's data, cache and state
///   directories the check reads (`tools.rs`, `mise_data`, `mise_cache`, `mise_state`).
///
/// These are the installer variables the `tools` verb reads (`INSTALLER_VARIABLES` in
/// `usher-cli/src/lib.rs`), so the child looks where the check looks.
pub const ENV_ALLOWLIST: &[&str] = &[
    "HOME",
    "PATH",
    "TMPDIR",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "HOMEBREW_REPOSITORY",
    "HOMEBREW_PREFIX",
    "HOMEBREW_CACHE",
    "MISE_DATA_DIR",
    "MISE_CACHE_DIR",
    "MISE_STATE_DIR",
];

/// Programs whose allowed invocation is the table entry and nothing more.
const EXACT_PROGRAMS: &[&str] = &["brew"];

/// Programs whose allowed invocation is the table entry as a fixed prefix plus exactly one
/// more argument, which is a name and never an option.
const PREFIX_PLUS_ONE_PROGRAMS: &[&str] = &["mise"];

/// Whether `argv` is one of the commands usher may run: a brew entry matches exactly, and
/// a mise entry matches as its fixed prefix plus one argument that is not empty and does
/// not start with `-`.
pub fn is_allowed(argv: &[&str]) -> bool {
    let Some(program) = argv.first() else {
        return false;
    };
    allowed_invocations().iter().any(|entry| {
        if entry.first() != Some(program) {
            false
        } else if EXACT_PROGRAMS.contains(program) {
            argv == *entry
        } else if PREFIX_PLUS_ONE_PROGRAMS.contains(program) {
            argv.len() == entry.len() + 1
                && argv.starts_with(entry)
                && argv.last().is_some_and(|name| is_name(name))
        } else {
            false
        }
    })
}

/// A name the runner may pass as the one argument: not empty, and not an option.
fn is_name(argument: &str) -> bool {
    !argument.is_empty() && !argument.starts_with('-')
}

/// How long one installer query may take (director's ruling under story 2.1). A chosen
/// value, not a measured one. It is not a setting.
pub const QUERY_TIME_LIMIT: Duration = Duration::from_secs(10);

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

    /// The same runner with a different limit, so a test need not wait for the real one.
    pub fn with_time_limit(self, limit: Duration) -> Self {
        // Red Gate stub: it answers wrongly on purpose.
        let _ = limit;
        self
    }

    /// How long one query of this runner may take.
    pub fn time_limit(&self) -> Duration {
        // Red Gate stub: it answers wrongly on purpose.
        Duration::ZERO
    }

    /// A runner whose inherited environment is this process's own. Only the allowlisted
    /// names are read, and a value that is not UTF-8 is left out.
    pub fn from_process_environment() -> Self {
        let parent = ENV_ALLOWLIST
            .iter()
            .filter_map(|name| {
                std::env::var(name)
                    .ok()
                    .map(|value| ((*name).to_string(), value))
            })
            .collect();
        Self::with_parent_environment(parent)
    }
}

impl Runner for ProcessRunner {
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String> {
        let text = argv.join(" ");
        if !is_allowed(argv) {
            return Err(format!("the command `{text}` is not allowed to run"));
        }
        let mut command = Command::new(argv[0]);
        command.args(&argv[1..]);
        command.env_clear();
        for name in ENV_ALLOWLIST {
            if let Some((_, value)) = self.parent.iter().find(|(n, _)| n == name) {
                command.env(name, value);
            }
        }
        // A query pair is set after the inherited names, so it wins over one of the same name.
        for (name, value) in env {
            command.env(name, value);
        }
        command.stdin(Stdio::null());
        command.stderr(Stdio::null());
        let output = command
            .output()
            .map_err(|e| format!("the command `{text}` could not start: {e}"))?;
        let status = output
            .status
            .code()
            .ok_or_else(|| format!("the command `{text}` ended without an exit status"))?;
        Ok(RunOutput {
            status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        })
    }
}
