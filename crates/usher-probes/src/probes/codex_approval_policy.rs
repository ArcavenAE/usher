//! Probe: codex fails with a hard error on `approval_policy = "untrusted"`.
//!
//! Codex retired that value (removal PR 39630, merged 2026-08-20; by reference,
//! the first release that carried it is recorded with the knowledge item, not
//! here). The probe shows what the installed codex does with it. The control
//! writes a valid value, `on-request`, to the scratch codex config and starts
//! `codex debug prompt-input` in a scratch project: it needs exit 0 and no
//! complaint. The claim writes `"untrusted"` and holds when the same command
//! exits nonzero and stderr says that value is no longer supported. Only
//! stderr counts. The entry it supports is "fail".

use std::{ffi::OsStr, fs, io, path::Path};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, HarnessKind, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

const COMPLAINT: &str = "no longer supported";
const VALUE: &str = "approval_policy = \"untrusted\"";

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
    // The harness reads the project it starts in, so it starts in a scratch
    // one. The directory exists before the first start; when it cannot be
    // made, that start fails and the probe is not run.
    let project = scratch.root().join("proj");
    let _ = fs::create_dir_all(&project);
    let project = fs::canonicalize(&project).unwrap_or(project);
    let mut spec = Spec::new("codex-approval-policy-untrusted", "codex")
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
            write_policy(launcher, "on-request")
                .map_err(|err| format!("the config was not written: {err}"))?;
            let run = prompt_input(harness, launcher)?;
            if !run.status_ok {
                return Err("a valid approval_policy exited nonzero".to_string());
            }
            if run.stderr.contains(COMPLAINT) {
                return Err("a valid approval_policy is complained about".to_string());
            }
            Ok(())
        },
        |harness, launcher| {
            write_policy(launcher, "untrusted")
                .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            let run = prompt_input(harness, launcher).map_err(Unmeasured::Broken)?;
            Ok(!run.status_ok
                && run
                    .stderr
                    .lines()
                    .any(|line| line.contains(VALUE) && line.contains(COMPLAINT)))
        },
    )
}

struct Run {
    status_ok: bool,
    stderr: String,
}

/// Starts `codex debug prompt-input` and returns its exit state and stderr
/// without color codes.
fn prompt_input(harness: &Harness, launcher: &Launcher<'_>) -> Result<Run, String> {
    let output = launcher
        .run(&harness.path, &["debug", "prompt-input"])
        .map_err(|err| format!("`codex debug prompt-input` did not run: {err}"))?;
    Ok(Run {
        status_ok: output.status.success(),
        stderr: strip_color(&String::from_utf8_lossy(&output.stderr)),
    })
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

/// Writes the scratch codex config with the one `approval_policy` value.
fn write_policy(launcher: &Launcher<'_>, value: &str) -> io::Result<()> {
    let path: &Path = &launcher.harness_home().join("config.toml");
    fs::write(path, format!("approval_policy = \"{value}\"\n"))
}
