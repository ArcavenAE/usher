//! Probe: codex logs an ignored project-local config key at error level.
//!
//! The probe builds a trusted project under the scratch root and starts
//! `codex app-server` in it, which reads the project's config once at startup
//! and exits when its stdin closes. The control runs it with a project config
//! that holds no ignored key and needs a clean exit and no "Ignored
//! unsupported project-local config keys" line, so the line is not logged
//! unconditionally. The claim adds `notify`, a key codex ignores in a project
//! config, and holds when stderr then carries an ERROR-level line of that
//! kind, naming the project's config file and the key. Only stderr counts.
//! The trust entry is keyed by the project's canonical path, which is the key
//! codex matches; an untrusted project logs nothing.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, HarnessKind, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

const LINE_START: &str = "Ignored unsupported project-local config keys in ";
const KEY: &str = "notify";

/// Runs the probe under `scratch`, looking for `codex` on `search_path`
/// (or `PATH` when `None`), on the host's own network state.
pub fn probe(
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    probe_on(host_state(), scratch, today, search_path)
}

/// As [`probe`], on a host taken to deny the network or not.
pub fn probe_on(
    host: Network,
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    // The first start runs in the project, so the directory exists before it.
    // When it cannot be made, that start fails and the probe is not run.
    let project = scratch.root().join("proj");
    let _ = fs::create_dir_all(&project);
    let project = fs::canonicalize(&project).unwrap_or(project);
    let config_file = project.join(".codex/config.toml");
    let mut spec = Spec::new("codex-ignored-project-key", "codex")
        .harness(HarnessKind::Codex)
        .working_dir(&project);
    if let Some(path) = search_path {
        spec = spec.search_path(path);
    }
    run_with_host_state(
        host,
        &spec,
        scratch,
        today,
        |harness, launcher| {
            write_trust(launcher, &project)
                .and_then(|()| write_file(&config_file, "model_verbosity = \"low\"\n"))
                .map_err(|err| format!("the fixtures were not written: {err}"))?;
            let stderr = app_server_stderr(harness, launcher)?;
            if stderr.lines().any(|line| line.contains(LINE_START)) {
                return Err("an ignored-key line is logged with no ignored key".to_string());
            }
            Ok(())
        },
        |harness, launcher| {
            write_file(
                &config_file,
                &format!("model_verbosity = \"low\"\n{KEY} = [\"true\"]\n"),
            )
            .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            let stderr = app_server_stderr(harness, launcher).map_err(Unmeasured::Broken)?;
            Ok(stderr
                .lines()
                .any(|line| names_the_key_at_error_level(line, &config_file)))
        },
    )
}

/// What `codex app-server` writes on stderr, without color codes, when it is
/// started in the project and its stdin is closed.
fn app_server_stderr(harness: &Harness, launcher: &Launcher<'_>) -> Result<String, String> {
    let output = launcher
        .run(&harness.path, &["app-server"])
        .map_err(|err| format!("`codex app-server` did not run: {err}"))?;
    if !output.status.success() {
        return Err(format!("`codex app-server` exited with {}", output.status));
    }
    Ok(strip_color(&String::from_utf8_lossy(&output.stderr)))
}

/// Removes ANSI color sequences (`ESC [ ... letter`).
fn strip_color(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `line` is an ERROR-level ignored-key line for `config_file` that
/// lists [`KEY`].
fn names_the_key_at_error_level(line: &str, config_file: &Path) -> bool {
    let Some((head, rest)) = line.split_once(LINE_START) else {
        return false;
    };
    if !head.split_whitespace().any(|word| word == "ERROR") {
        return false;
    }
    let Some(keys) = rest.strip_prefix(&format!("{}: ", config_file.display())) else {
        return false;
    };
    let keys = keys
        .split(". ")
        .next()
        .unwrap_or(keys)
        .trim_end_matches('.');
    keys.split(", ").any(|key| key == KEY)
}

fn write_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

/// Writes the codex config with an explicit trusted entry for `project`,
/// keyed by its canonical path.
fn write_trust(launcher: &Launcher<'_>, project: &Path) -> io::Result<()> {
    let key: PathBuf = project.to_path_buf();
    let key = key
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    write_file(
        &launcher.harness_home().join("config.toml"),
        &format!("[projects.\"{key}\"]\ntrust_level = \"trusted\"\n"),
    )
}
