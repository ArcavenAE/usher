//! The behind-check of `usher tools` (story 2.1, part 2): ask each installer for the
//! newest version of an installed tool and say whether the installed copy is behind.
//!
//! Operator ruling I-1094: the installer makes its own network calls, both runs are
//! delegated under AD-15, and usher sends nothing itself. Director ruling 01M98X7109,
//! under I-1094: absence from an installer's outdated list is not evidence that a tool is
//! current. A tool reads current only on a positive sign that the installer reached its
//! source, and otherwise reads unknown. For mise the query is `mise latest <tool>`, one
//! per tool, because `mise outdated --json` prints `{}` offline. For brew the query is
//! `brew outdated --json=v2`, trusted only while brew's own API cache is fresh. The check
//! has its own off switch: a config key, with an environment variable that overrides it,
//! and no command-line flag.
//!
//! This is the Red Gate stub. It has the API the tests call and gives wrong answers on
//! purpose, so each test fails on its assertion and not on a build error.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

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

/// The age of a file, as the check reads brew's API cache.
pub trait ApiCache {
    /// How long ago `path` was last written. An error means the age could not be read
    /// (the file is missing or unreadable) and carries the cause.
    fn age(&self, path: &Path) -> Result<Duration, String>;
}

/// How old brew's API cache may be and still count as fresh: 86400 seconds, director's
/// ruling 01M98XQ9GY. It matches brew's default auto-update interval,
/// `HOMEBREW_AUTO_UPDATE_SECS` (`Library/Homebrew/env_config.rb:115-129`, default at
/// `:128`).
pub const BREW_API_BOUND: Duration = Duration::from_secs(86_400);

/// The brew API cache file, relative to `$(brew --cache)`, with the host's bottle tag
/// standing in for `<tag>`: the path director accepted under I-1094.
pub const BREW_API_CACHE_TEMPLATE: &str = "api/internal/packages.<tag>.jws.json";

/// The brew API cache file for a cache directory and a bottle tag, following
/// [`BREW_API_CACHE_TEMPLATE`].
pub fn brew_api_cache_path(cache_dir: &Path, bottle_tag: &str) -> PathBuf {
    let _ = bottle_tag;
    cache_dir.to_path_buf()
}

/// Where the check reads brew's API cache and how old it may be.
///
/// [`BrewApi::standard`] builds the ruled source: the bound is [`BREW_API_BOUND`]. The
/// fields stay public so a test can pass its own values.
#[derive(Clone, Copy)]
pub struct BrewApi<'a> {
    /// Reads the age of the cache file.
    pub cache: &'a dyn ApiCache,
    /// The cache file the age is read from.
    pub path: &'a Path,
    /// A cache younger than this is fresh; one this old or older is stale.
    pub bound: Duration,
}

impl<'a> BrewApi<'a> {
    /// The ruled brew source: the given cache file, read against [`BREW_API_BOUND`].
    pub fn standard(cache: &'a dyn ApiCache, path: &'a Path) -> Self {
        Self {
            cache,
            path,
            bound: Duration::ZERO,
        }
    }
}

/// The environment an installer's query carries.
pub fn query_env(installer: Installer) -> &'static [(&'static str, &'static str)] {
    let _ = installer;
    &[("MISE_OFFLINE", "1")]
}

/// Fills in the current version and the verdict of each row: brew's outdated query at
/// most once, and one `mise latest <tool>` per mise tool.
pub fn check_rows(
    rows: Vec<(ToolRow, Recorded)>,
    switch: CheckSwitch,
    runner: &dyn Runner,
    brew_api: &BrewApi<'_>,
) -> Vec<ToolRow> {
    let _ = (switch, runner, brew_api);
    rows.into_iter()
        .map(|(row, _)| ToolRow {
            verdict: Verdict::Current,
            ..row
        })
        .collect()
}
