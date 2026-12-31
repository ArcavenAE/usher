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
//! The check runs nothing itself. Every command goes through the [`Runner`] port and the
//! cache age through [`ApiCache`], so this module names no process API (AD-15).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    Hint, HintKind, InstallState, Installer, Reading, Recorded, ToolRow, Verdict, command_text,
    no_update_env, tools::version_order,
};

/// The config key that turns the behind-check on or off.
pub const BEHIND_CHECK_KEY: &str = "tools.behind_check";

/// The environment variable that overrides the config key.
pub const BEHIND_CHECK_ENV: &str = "USHER_BEHIND_CHECK";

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
    let (value, from) = match (env, config) {
        (Some(value), _) => (value, BEHIND_CHECK_ENV),
        (None, Some(value)) => (value, BEHIND_CHECK_KEY),
        (None, None) => return Ok(CheckSwitch::On),
    };
    match value.trim() {
        "on" => Ok(CheckSwitch::On),
        "off" => Ok(CheckSwitch::Off),
        other => Err(format!(
            "{from} is \"{other}\"; it must be \"on\" or \"off\""
        )),
    }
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
    cache_dir
        .join("api")
        .join("internal")
        .join(format!("packages.{bottle_tag}.jws.json"))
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
            bound: BREW_API_BOUND,
        }
    }
}

/// The environment an installer's query carries.
///
/// Brew's is the no-update set. Mise's is empty: mise asks its own network for the latest
/// version, and `MISE_OFFLINE` would let it answer from a cache and pass for a sign that it
/// reached its source (director 01M98XQ9GY, "the empty query env stands").
pub fn query_env(installer: Installer) -> &'static [(&'static str, &'static str)] {
    match installer {
        Installer::Brew => no_update_env(Installer::Brew),
        Installer::Mise => &[],
    }
}

const BREW_ARGV: [&str; 3] = ["brew", "outdated", "--json=v2"];
const BREW_COMMAND: &str = "brew outdated --json=v2";
const OFF_REASON: &str = "the version check is off";
const NOT_KNOWN_REASON: &str = "the installed version is not known, so there is nothing to compare";

/// Fills in the current version and the verdict of each row: brew's outdated query at
/// most once, and one `mise latest <tool>` per mise tool.
///
/// A row that is missing, has no installer or already carries an error is left as it was.
pub fn check_rows(
    rows: Vec<(ToolRow, Recorded)>,
    switch: CheckSwitch,
    runner: &dyn Runner,
    brew_api: &BrewApi<'_>,
) -> Vec<ToolRow> {
    let mut brew = BrewAnswer::NotAsked;
    rows.into_iter()
        .map(|(row, recorded)| {
            if row.state != InstallState::Installed || row.verdict == Verdict::Error {
                return row;
            }
            if switch == CheckSwitch::Off {
                return unknown(row, OFF_REASON);
            }
            let Reading::Known(installed) = &row.installed else {
                return unknown(row, NOT_KNOWN_REASON);
            };
            let installed = installed.clone();
            match recorded.installer {
                Installer::Brew => {
                    if matches!(brew, BrewAnswer::NotAsked) {
                        brew = ask_brew(runner, brew_api);
                    }
                    brew_row(row, recorded, &installed, &brew)
                }
                Installer::Mise => mise_row(row, recorded, &installed, runner),
            }
        })
        .collect()
}

fn unknown(row: ToolRow, why: &str) -> ToolRow {
    ToolRow {
        current: Reading::Unknown(why.to_string()),
        verdict: Verdict::Unknown(why.to_string()),
        error: None,
        hint: None,
        ..row
    }
}

fn errored(row: ToolRow, what: String) -> ToolRow {
    ToolRow {
        current: Reading::Unknown(what.clone()),
        verdict: Verdict::Error,
        error: Some(what),
        hint: None,
        ..row
    }
}

fn behind(row: ToolRow, installer: Installer, package: &str, current: String) -> ToolRow {
    ToolRow {
        current: Reading::Known(current),
        verdict: Verdict::Behind,
        error: None,
        hint: Some(Hint {
            kind: HintKind::Update,
            command: command_text(installer, HintKind::Update, package),
            source: installer.name().to_string(),
        }),
        ..row
    }
}

fn current(row: ToolRow, version: String) -> ToolRow {
    ToolRow {
        current: Reading::Known(version),
        verdict: Verdict::Current,
        error: None,
        hint: None,
        ..row
    }
}

/// What brew's one outdated query came to, shared by every brew row of the run.
enum BrewAnswer {
    NotAsked,
    /// Fresh cache and a readable list: each entry's name and current version.
    Listed(Vec<(String, String)>),
    /// Reads unknown for every brew row, with the reason.
    Unknown(String),
    /// Reads as an error row for every brew row, with the detail.
    Failed(String),
}

fn ask_brew(runner: &dyn Runner, api: &BrewApi<'_>) -> BrewAnswer {
    let out = match runner.run(&BREW_ARGV, query_env(Installer::Brew)) {
        Ok(out) => out,
        Err(cause) => {
            return BrewAnswer::Unknown(format!("{BREW_COMMAND} could not be run: {cause}"));
        }
    };
    if out.status != 0 {
        return BrewAnswer::Failed(format!(
            "`{BREW_COMMAND}` failed with exit status {}",
            out.status
        ));
    }
    let listed = match parse_outdated(&out.stdout) {
        Ok(listed) => listed,
        Err(detail) => return BrewAnswer::Failed(format!("`{BREW_COMMAND}` {detail}")),
    };
    match api.cache.age(api.path) {
        Err(cause) => BrewAnswer::Unknown(format!(
            "brew's API cache could not be read, so its answer proves nothing: {cause}"
        )),
        Ok(age) if age >= api.bound => BrewAnswer::Unknown(format!(
            "brew's API cache is stale ({} s old, bound {} s), so its answer proves nothing",
            age.as_secs(),
            api.bound.as_secs()
        )),
        Ok(_) => BrewAnswer::Listed(listed),
    }
}

fn parse_outdated(text: &str) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("did not print JSON: {error}"))?;
    let formulae = value
        .get("formulae")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "printed JSON with no `formulae` list".to_string())?;
    let mut listed = Vec::new();
    for entry in formulae {
        let name = entry.get("name").and_then(serde_json::Value::as_str);
        let current = entry
            .get("current_version")
            .and_then(serde_json::Value::as_str);
        match (name, current) {
            (Some(name), Some(current)) => listed.push((name.to_string(), current.to_string())),
            _ => return Err("printed a formula with no name or current version".to_string()),
        }
    }
    Ok(listed)
}

fn brew_row(row: ToolRow, recorded: Recorded, installed: &str, answer: &BrewAnswer) -> ToolRow {
    match answer {
        BrewAnswer::NotAsked => unknown(row, "brew was not asked"),
        BrewAnswer::Unknown(why) => unknown(row, why),
        BrewAnswer::Failed(what) => errored(row, what.clone()),
        BrewAnswer::Listed(listed) => {
            match listed.iter().find(|(name, _)| name == recorded.package) {
                Some((_, newest)) => behind(row, Installer::Brew, recorded.package, newest.clone()),
                // A tap formula. The age checked is that of brew's core API cache.
                None if recorded.package.contains('/') => unknown(
                    row,
                    "brew did not list it, and a tap checkout may be old, so that proves nothing",
                ),
                None => current(row, installed.to_string()),
            }
        }
    }
}

fn mise_row(row: ToolRow, recorded: Recorded, installed: &str, runner: &dyn Runner) -> ToolRow {
    let command = format!("mise latest {}", recorded.package);
    let argv = ["mise", "latest", recorded.package];
    let out = match runner.run(&argv, query_env(Installer::Mise)) {
        Ok(out) => out,
        Err(cause) => return unknown(row, &format!("`{command}` could not be run: {cause}")),
    };
    if out.status != 0 {
        return unknown(
            row,
            &format!("`{command}` failed with exit status {}", out.status),
        );
    }
    let latest = out.stdout.trim();
    if latest.is_empty() {
        return unknown(row, &format!("`{command}` printed nothing"));
    }
    if !is_version(latest) {
        return unknown(row, &format!("`{command}` did not print a version"));
    }
    // An installed text can hold several versions, newest first; the newest is compared.
    let newest_installed = installed.split(", ").next().unwrap_or(installed);
    if version_order(latest, newest_installed) == std::cmp::Ordering::Greater {
        behind(row, Installer::Mise, recorded.package, latest.to_string())
    } else {
        current(row, latest.to_string())
    }
}

/// A single token that starts with a digit: the shape of a printed version.
fn is_version(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit()) && !text.contains(char::is_whitespace)
}
