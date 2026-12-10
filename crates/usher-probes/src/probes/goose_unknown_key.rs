//! Probe: goose carries an unknown config key without a warning.
//!
//! The Claude desktop app is not probed: it has no command that can be started
//! and read without a window, so its stale-key behavior cannot be observed
//! here. The entry this probe supports is for the goose CLI only.
//!
//! STUB for the Red Gate: it starts the harness once and reports a refuted
//! claim, so every test of the real behavior fails on an assertion.

use std::ffi::OsStr;

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{HarnessKind, NotRun, Spec, Unmeasured, run_with_host_state},
};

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
    let mut spec = Spec::new("goose-unknown-key-skipped", "goose").harness(HarnessKind::Goose);
    if let Some(path) = search_path {
        spec = spec.search_path(path);
    }
    run_with_host_state(
        host,
        &spec,
        scratch,
        today,
        |_, _| Ok(()),
        |harness, launcher| {
            launcher
                .run(&harness.path, &["--version"])
                .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            Ok(false)
        },
    )
}
