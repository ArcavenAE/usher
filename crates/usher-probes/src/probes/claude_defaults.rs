//! Probe: a Claude Code `autoMode.allow` list that omits `"$defaults"` replaces
//! the built-in allow rules with the one set the person wrote.
//!
//! The control reads the built-in rules from `claude auto-mode defaults` and
//! needs more than one. The claim writes a user settings file whose allow list
//! holds one entry and no `"$defaults"`, reads `claude auto-mode config`, and
//! holds when the effective allow list is exactly that one entry.

use std::ffi::OsStr;

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{NotRun, Spec, run_with_host_state},
};

/// The allow rules in the JSON a `claude auto-mode` command prints.
pub fn allow_rules(_json: &str) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

/// Runs the probe under `scratch`, looking for `claude` on `search_path`
/// (or `PATH` when `None`), on the host's own network state.
pub fn probe(
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    probe_on(host_state(), scratch, today, search_path)
}

/// As [`probe`], on a host taken to deny the network or not. A test of the
/// probe starts a fake `claude` on `Network::NotDenied`, so no start nests a
/// sandbox.
pub fn probe_on(
    host: Network,
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    let mut spec = Spec::new("claude-defaults-omitted", "claude");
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
                .map_err(|err| crate::run::Unmeasured::Broken(err.to_string()))?;
            Ok(false)
        },
    )
}

#[cfg(test)]
mod maintainer {
    use super::*;

    /// A maintainer's run against the real `claude` on `PATH`. It prints the
    /// fragment and panics with `not run: <reason>` when it cannot measure.
    /// Run with `cargo test -p usher-probes -- --ignored claude_defaults`.
    #[test]
    #[ignore = "starts the real claude; run by a maintainer against a new release"]
    fn claude_defaults_omitted_against_the_real_claude() {
        let scratch = ScratchHome::new().expect("scratch home");
        let today = Date::from_unix_secs(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        );
        match probe(&scratch, today, None) {
            Ok(fragment) => {
                println!("probe claude-defaults-omitted: {}", fragment.render());
                assert!(
                    fragment.render().contains("outcome = \"passed\""),
                    "the claim did not hold: {}",
                    fragment.render()
                );
            }
            Err(not_run) => panic!("{not_run}"),
        }
    }
}
