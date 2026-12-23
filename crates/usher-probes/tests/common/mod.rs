//! Shared helpers: a fake harness binary that prints a version line.

#![allow(dead_code)] // each test file uses a different part

use std::{fs, io::Write, os::unix::fs::PermissionsExt, path::PathBuf, sync::OnceLock};

use usher_probes::run::{Harness, Launcher, Unmeasured};
use usher_testkit::ScratchHome;

/// Writes an executable `name` that prints `version_line` for any arguments
/// and returns the directory that holds it.
pub fn fake_harness(scratch: &ScratchHome, name: &str, version_line: &str) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join(name);
    fs::write(&path, format!("#!/bin/sh\necho '{version_line}'\n")).expect("script written");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

/// A claim that starts the harness through the launcher and holds.
pub fn hold(harness: &Harness, launcher: &Launcher<'_>) -> Result<bool, Unmeasured> {
    launcher
        .run(&harness.path, &["--version"])
        .map_err(|err| Unmeasured::Broken(err.to_string()))?;
    Ok(true)
}

/// A claim that starts the harness through the launcher and does not hold.
pub fn refute(harness: &Harness, launcher: &Launcher<'_>) -> Result<bool, Unmeasured> {
    hold(harness, launcher).map(|_| false)
}

/// What `sandbox-exec` prints when it cannot apply a profile because the
/// process is already inside a sandbox. It exits 71.
const NESTED_REFUSAL: &str = "sandbox-exec: sandbox_apply: Operation not permitted";

/// What a test that needs `sandbox-exec` does on this host.
#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    Run,
    Skip,
    FailInCi,
}

/// Reads the result of a trivial `sandbox-exec` call. Only the exact nested
/// refusal skips; every other result runs the test, which then passes or fails
/// on its own.
pub fn gate(code: Option<i32>, stderr: &str, ci: bool) -> Gate {
    if code != Some(71) || stderr.trim_end() != NESTED_REFUSAL {
        Gate::Run
    } else if ci {
        Gate::FailInCi
    } else {
        Gate::Skip
    }
}

/// Acts on the gate and says whether the test returns early.
pub fn apply(gate: &Gate, test: &str, out: &mut dyn Write) -> bool {
    match gate {
        Gate::Run => false,
        Gate::Skip => {
            // One write, so lines from tests running in parallel do not interleave.
            let line = format!("SKIP {test}: nested sandbox, {NESTED_REFUSAL} (exit 71)\n");
            out.write_all(line.as_bytes())
                .expect("the skip line is written");
            true
        }
        Gate::FailInCi => {
            panic!("{test}: {NESTED_REFUSAL} (exit 71), and in CI a skip is a failure")
        }
    }
}

/// The one trivial `sandbox-exec` call, made once in each test binary.
fn trivial_call() -> &'static (Option<i32>, String) {
    static RESULT: OnceLock<(Option<i32>, String)> = OnceLock::new();
    RESULT.get_or_init(|| {
        let scratch = ScratchHome::new().expect("scratch home");
        let output = scratch
            .command("/usr/bin/sandbox-exec")
            .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
            .output();
        match output {
            Ok(output) => (
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ),
            // No `sandbox-exec` here: not the nested refusal, so the test runs.
            Err(err) => (None, err.to_string()),
        }
    })
}

/// Call first in a test that starts a child under `sandbox-exec`, and return
/// when it says so. The line goes straight to stderr, which the test harness
/// does not capture, so a skip shows in a passing run.
pub fn skip_without_sandbox(test: &str) -> bool {
    let (code, stderr) = trivial_call();
    let ci = std::env::var_os("CI").is_some_and(|value| !value.is_empty());
    apply(&gate(*code, stderr, ci), test, &mut std::io::stderr())
}
