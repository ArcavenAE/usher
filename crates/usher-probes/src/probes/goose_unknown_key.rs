//! Probe: goose carries an unknown config key without a warning.
//!
//! Story 1.13 names the Claude desktop app as a supported harness, and 3d does
//! not probe it, because it has no command that can be started and read
//! without a window; the entry this probe supports is for the goose CLI.
//!
//! The probe starts `goose info -v` in a scratch project, which prints the
//! config file's keys in a configuration dump. The control writes a config
//! with the known keys `GOOSE_PROVIDER` and `GOOSE_MODEL` and needs exit 0 and
//! both keys echoed on stdout, which shows goose reads the file. The claim adds
//! an unknown key and holds when the same command exits 0, echoes the key on
//! exactly one stdout line, mentions it on no other line, and prints nothing
//! on stderr that the control run did not also print. The entry it supports is
//! "skip silently".
//!
//! The control is not `goose doctor`: with a valid config, doctor starts a
//! session and does not end (it hit a 40 s alarm, exit 142, on goose 1.59.1),
//! so it cannot serve as a bounded instrument. Do not retry it here.

use std::{ffi::OsStr, fs, io};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, HarnessKind, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

const KNOWN: &str = "GOOSE_PROVIDER: openai\nGOOSE_MODEL: gpt-4o\n";
const UNKNOWN_LINE: &str = "zzz_unknown_key: 1";
const KEY: &str = "zzz_unknown_key";

/// Runs the probe under `scratch`, looking for `goose` on `search_path`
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
    // The harness starts in a scratch project. The directory exists before
    // the first start; when it cannot be made, that start fails and the probe
    // is not run.
    let project = scratch.root().join("proj");
    let _ = fs::create_dir_all(&project);
    let project = fs::canonicalize(&project).unwrap_or(project);
    let mut spec = Spec::new("goose-unknown-key-skipped", "goose")
        .harness(HarnessKind::Goose)
        .working_dir(&project);
    if let Some(path) = search_path {
        spec = spec.search_path(path);
    }
    // The control run's stderr, kept for the claim to compare against.
    let control_stderr = std::cell::RefCell::new(String::new());
    run_with_host_state(
        host,
        &spec,
        scratch,
        today,
        |harness, launcher| {
            let run = info(harness, launcher, KNOWN)?;
            for line in ["GOOSE_PROVIDER: openai", "GOOSE_MODEL: gpt-4o"] {
                if !run.stdout.lines().any(|seen| seen.trim() == line) {
                    return Err(format!("`{line}` is not echoed in the dump"));
                }
            }
            *control_stderr.borrow_mut() = run.stderr;
            Ok(())
        },
        |harness, launcher| {
            let config = format!("{KNOWN}{UNKNOWN_LINE}\n");
            let run = info(harness, launcher, &config).map_err(Unmeasured::Broken)?;
            let echoes = run
                .stdout
                .lines()
                .filter(|line| line.trim() == UNKNOWN_LINE)
                .count();
            let mentions = run.stdout.lines().filter(|line| line.contains(KEY)).count();
            let control = control_stderr.borrow();
            let adds_to_stderr = run
                .stderr
                .lines()
                .any(|line| !control.lines().any(|known| known == line));
            Ok(echoes == 1 && mentions == 1 && !run.stderr.contains(KEY) && !adds_to_stderr)
        },
    )
}

/// What one `goose info -v` run printed.
struct Run {
    stdout: String,
    stderr: String,
}

/// Writes `config` as the goose config file and runs `goose info -v`, which
/// must exit 0.
fn info(harness: &Harness, launcher: &Launcher<'_>, config: &str) -> Result<Run, String> {
    write_config(launcher, config)
        .map_err(|err| format!("the config file was not written: {err}"))?;
    let output = launcher
        .run(&harness.path, &["info", "-v"])
        .map_err(|err| format!("`goose info -v` did not run: {err}"))?;
    if !output.status.success() {
        return Err(format!("`goose info -v` exited with {}", output.status));
    }
    Ok(Run {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn write_config(launcher: &Launcher<'_>, config: &str) -> io::Result<()> {
    let dir = launcher.harness_home().join(".config/goose");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("config.yaml"), config)
}
