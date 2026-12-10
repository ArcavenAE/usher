//! Probe: Claude Code skips an unknown settings key silently.
//!
//! Story 1.13 names the Claude desktop app as a supported harness. This probe
//! does not cover it, because the desktop app has no command that can be
//! started and read without a window, so its stale-key behavior cannot be
//! observed here. The entry this probe supports is for Claude Code only.
//!
//! The probe starts `claude doctor` in a scratch project and reads only its
//! settings report on stdout: the "Invalid settings" section. Doctor also
//! prints connectivity and installation lines; those are ignored. Two
//! controls show the instrument reports a settings problem: a valid settings
//! file gives no section, and a file with the invalid permission rule `Bash((`
//! gives the section with a "was skipped" line. The claim adds an unknown
//! top-level key to the valid file and holds when doctor exits 0, prints no
//! section, and names the key on neither stream. The entry it supports is
//! "skip silently".

use std::{ffi::OsStr, fs, io};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

const VALID: &str = "{\"permissions\":{\"allow\":[\"Bash(git status)\"]}}\n";
const INVALID_RULE: &str = "{\"permissions\":{\"allow\":[\"Bash((\"]}}\n";
const WITH_UNKNOWN_KEY: &str =
    "{\"zzzUnknownKey\":1,\"permissions\":{\"allow\":[\"Bash(git status)\"]}}\n";
const KEY: &str = "zzzUnknownKey";
const SECTION: &str = "Invalid settings";

/// Runs the probe under `scratch`, looking for `claude` on `search_path`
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
    // Doctor reads the project it starts in, so it starts in a scratch one.
    // The directory exists before the first start; when it cannot be made,
    // that start fails and the probe is not run.
    let project = scratch.root().join("proj");
    let _ = fs::create_dir_all(&project);
    let project = fs::canonicalize(&project).unwrap_or(project);
    let mut spec = Spec::new("claude-unknown-key-skipped", "claude").working_dir(&project);
    if let Some(path) = search_path {
        spec = spec.search_path(path);
    }
    run_with_host_state(
        host,
        &spec,
        scratch,
        today,
        |harness, launcher| {
            let valid = doctor(harness, launcher, VALID)?;
            if valid.has_section() {
                return Err("a valid settings file is reported as invalid".to_string());
            }
            let invalid = doctor(harness, launcher, INVALID_RULE)?;
            if !invalid.has_section() || !invalid.reports_skipped_rule() {
                return Err("an invalid permission rule is not reported as skipped".to_string());
            }
            Ok(())
        },
        |harness, launcher| {
            let run = doctor(harness, launcher, WITH_UNKNOWN_KEY).map_err(Unmeasured::Broken)?;
            Ok(!run.has_section() && !run.names_the_key())
        },
    )
}

/// What one `claude doctor` run printed, without color codes.
struct Report {
    stdout: String,
    stderr: String,
}

impl Report {
    /// Whether stdout has the "Invalid settings" section header.
    fn has_section(&self) -> bool {
        self.stdout.lines().any(|line| line.trim() == SECTION)
    }

    /// Whether stdout says the invalid rule was skipped.
    fn reports_skipped_rule(&self) -> bool {
        self.stdout
            .lines()
            .any(|line| line.contains("Bash((") && line.contains("was skipped"))
    }

    /// Whether either stream names the unknown key.
    fn names_the_key(&self) -> bool {
        self.stdout.contains(KEY) || self.stderr.contains(KEY)
    }
}

/// Writes `settings` as the user settings file and runs `claude doctor`,
/// which must exit 0.
fn doctor(harness: &Harness, launcher: &Launcher<'_>, settings: &str) -> Result<Report, String> {
    write_settings(launcher, settings)
        .map_err(|err| format!("the settings file was not written: {err}"))?;
    let output = launcher
        .run(&harness.path, &["doctor"])
        .map_err(|err| format!("`claude doctor` did not run: {err}"))?;
    if !output.status.success() {
        return Err(format!("`claude doctor` exited with {}", output.status));
    }
    Ok(Report {
        stdout: strip_color(&String::from_utf8_lossy(&output.stdout)),
        stderr: strip_color(&String::from_utf8_lossy(&output.stderr)),
    })
}

fn write_settings(launcher: &Launcher<'_>, settings: &str) -> io::Result<()> {
    let dir = launcher.harness_home().join(".claude");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("settings.json"), settings)
}

/// Removes ANSI escape sequences (`ESC [ ... letter`).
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
