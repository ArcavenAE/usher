//! The behind-check of the `tools` verb (story 2.1, part 3): the switch from usher's own
//! `config.toml`, the age of brew's API cache, and the rows handed to
//! [`usher_core::check_rows`].
//!
//! Nothing here runs a process. The installer queries go through the [`Runner`] port, and
//! this module writes nothing.

use std::{
    ffi::OsStr,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use usher_core::{
    ApiCache, BEHIND_CHECK_KEY, BrewApi, CheckSwitch, InstallState, Installer, Reading, Runner,
    ToolRow, UsherError, Verdict, check_rows, render_rows, resolve_switch,
};

use crate::tools::{ToolsContext, check_tools_args, read_tools_recorded};

/// usher's own configuration file, in the state directory. It is read and never written.
const CONFIG_FILE: &str = "config.toml";

const STEP: &str = "read the behind-check switch";

/// What the behind-check of the verb reads besides the installers' files: where usher's
/// own `config.toml` is, the environment override, and the runner the queries go through.
pub struct CheckInputs<'a> {
    /// The state directory (AD-1). `config.toml` is read from it and never written.
    pub state_dir: &'a Path,
    /// The value of `USHER_BEHIND_CHECK`, if the variable is set.
    pub switch_env: Option<&'a str>,
    /// The `PATH` the runner looks `brew` up in.
    pub search_path: Option<&'a OsStr>,
    /// The runner port every installer query goes through.
    pub runner: &'a dyn Runner,
}

/// [`crate::run_tools`] with the behind-check filled in.
pub fn run_tools_checked(
    args: &[String],
    context: &ToolsContext,
    check: &CheckInputs<'_>,
) -> Result<String, UsherError> {
    check_tools_args(args)?;
    let switch = read_switch(check.state_dir, check.switch_env)?;
    // With no brew found there is no installed brew row, so the directory is never read.
    let cache_dir = context
        .paths
        .brew
        .as_ref()
        .map(|brew| brew.cache.join("api").join("internal"))
        .unwrap_or_default();
    let brew_api = BrewApi::standard(&BrewCacheDir, &cache_dir);
    let mut rows = read_tools_recorded(&context.specs, &context.paths);
    if let Some(brew) = &context.paths.brew
        && switch == CheckSwitch::On
        && another_brew(check.search_path, &brew.prefix)
    {
        for (row, recorded) in &mut rows {
            if recorded.is_some_and(|recorded| recorded.installer == Installer::Brew)
                && row.state == InstallState::Installed
                && row.verdict != Verdict::Error
            {
                let why = "the brew on PATH is not the one these files belong to".to_string();
                row.current = Reading::Unknown(why.clone());
                row.verdict = Verdict::Unknown(why);
                // Not handed to the check, so brew is not asked about it.
                *recorded = None;
            }
        }
    }
    Ok(render_rows(&checked(rows, switch, check.runner, &brew_api)))
}

/// Whether the first `brew` on `search_path` is outside `prefix`. With none found the
/// query itself reports that brew could not be run.
fn another_brew(search_path: Option<&OsStr>, prefix: &Path) -> bool {
    let executable = |dir: &PathBuf| {
        fs::metadata(dir.join("brew"))
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    // A query runs in the root directory, so a relative entry is relative to it.
    let found = search_path.and_then(|path| {
        std::env::split_paths(path)
            .map(|dir| Path::new("/").join(dir))
            .find(executable)
    });
    found.is_some_and(|dir| fs::canonicalize(dir).ok() != fs::canonicalize(prefix.join("bin")).ok())
}

/// [`check_rows`] over the rows that have an installer, each row kept in its place.
fn checked(
    rows: Vec<(ToolRow, Option<usher_core::Recorded>)>,
    switch: CheckSwitch,
    runner: &dyn Runner,
    brew_api: &BrewApi<'_>,
) -> Vec<ToolRow> {
    let owned = rows
        .iter()
        .filter_map(|(row, recorded)| recorded.map(|recorded| (row.clone(), recorded)))
        .collect();
    let mut answered = check_rows(owned, switch, runner, brew_api).into_iter();
    rows.into_iter()
        .map(|(row, recorded)| match recorded {
            // `check_rows` returns one row per row given, in order.
            Some(_) => answered.next().unwrap_or(row),
            None => row,
        })
        .collect()
}

fn config_error(check: &str, status: String) -> UsherError {
    UsherError::new(
        STEP,
        check,
        status,
        "fix or remove the setting, then run `usher tools`",
    )
}

/// The switch from `config.toml` and the environment. An absent file means no value.
fn read_switch(state_dir: &Path, env: Option<&str>) -> Result<CheckSwitch, UsherError> {
    let config = read_config_value(&state_dir.join(CONFIG_FILE))?;
    resolve_switch(config.as_deref(), env)
        .map_err(|status| config_error("the behind-check switch is `on` or `off`", status))
}

fn read_config_value(path: &Path) -> Result<Option<String>, UsherError> {
    let shown = path.display();
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(config_error(
                "the configuration file can be read",
                format!("{shown}: {err}"),
            ));
        }
    };
    let doc: toml_edit::DocumentMut = text.parse().map_err(|err: toml_edit::TomlError| {
        config_error(
            "the configuration file is TOML",
            format!("{shown}: {}", err.message()),
        )
    })?;
    let Some(tools) = doc.get("tools") else {
        return Ok(None);
    };
    let Some(tools) = tools.as_table_like() else {
        return Err(config_error(
            "`tools` is a table",
            format!("{shown}: `tools` is not a table, so {BEHIND_CHECK_KEY} cannot be read"),
        ));
    };
    match tools.get("behind_check") {
        None => Ok(None),
        Some(item) => item.as_str().map(|v| Some(v.to_string())).ok_or_else(|| {
            config_error(
                "the behind-check switch is `on` or `off`",
                format!("{shown}: {BEHIND_CHECK_KEY} is not a string"),
            )
        }),
    }
}

/// Reads the age of brew's API cache file. Its name carries the host's bottle tag, which
/// usher cannot ask brew for, so the directory given is searched for the single
/// `packages.<tag>.jws.json` (director's ruling under I-1094). None, or more than one, is
/// an error, and the check then reads unknown. This assumes brew's internal cache layout.
struct BrewCacheDir;

impl ApiCache for BrewCacheDir {
    fn age(&self, dir: &Path) -> Result<Duration, String> {
        let file = single_packages_file(dir)?;
        let modified = fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .map_err(|err| format!("{}: {err}", file.display()))?;
        SystemTime::now()
            .duration_since(modified)
            .map_err(|_| format!("{}: modified in the future", file.display()))
    }
}

fn single_packages_file(dir: &Path) -> Result<PathBuf, String> {
    let none = || format!("no packages.*.jws.json in {}", dir.display());
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(none()),
        Err(err) => return Err(format!("{}: {err}", dir.display())),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("{}: {err}", dir.display()))?;
        let name = entry.file_name();
        let tag = name
            .to_str()
            .and_then(|name| name.strip_prefix("packages."))
            .and_then(|rest| rest.strip_suffix(".jws.json"));
        if tag.is_some_and(|tag| !tag.is_empty()) && entry.path().is_file() {
            found.push(entry.path());
        }
    }
    match found.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err(none()),
        _ => Err(format!(
            "more than one packages.*.jws.json in {}",
            dir.display()
        )),
    }
}
