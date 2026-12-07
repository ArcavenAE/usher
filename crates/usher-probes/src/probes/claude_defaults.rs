//! Probe: a Claude Code `autoMode.allow` list that omits `"$defaults"` replaces
//! the built-in allow rules with the one set the person wrote.
//!
//! The control reads the built-in rules from `claude auto-mode defaults` and
//! needs more than one. The claim writes a user settings file whose allow list
//! holds one entry and no `"$defaults"`, reads `claude auto-mode config`, and
//! holds when the effective allow list is exactly that one entry.

use std::{ffi::OsStr, fs};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

/// The one allow entry the claim writes, and expects as the whole effective list.
const ONLY_ENTRY: &str = "only-this";

/// The allow rules in the JSON a `claude auto-mode` command prints.
pub fn allow_rules(json: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| format!("the output is not JSON: {err}"))?;
    let allow = value
        .get("allow")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "the output has no `allow` array".to_string())?;
    allow
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "an `allow` entry is not a string".to_string())
        })
        .collect()
}

/// Starts `claude auto-mode <word>` through the launcher and reads its allow rules.
fn auto_mode_allow(
    harness: &Harness,
    launcher: &Launcher<'_>,
    word: &str,
) -> Result<Vec<String>, String> {
    let output = launcher
        .run(&harness.path, &["auto-mode", word])
        .map_err(|err| format!("`claude auto-mode {word}` did not run: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "`claude auto-mode {word}` exited with {}",
            output.status
        ));
    }
    allow_rules(&String::from_utf8_lossy(&output.stdout))
        .map_err(|err| format!("`claude auto-mode {word}`: {err}"))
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
        |harness, launcher| {
            let built_in = auto_mode_allow(harness, launcher, "defaults")?;
            if built_in.len() < 2 {
                return Err(format!(
                    "`claude auto-mode defaults` lists {} built-in allow rule(s); a replacement needs at least two to show",
                    built_in.len()
                ));
            }
            Ok(())
        },
        |harness, launcher| {
            let dir = launcher.harness_home().join(".claude");
            fs::create_dir_all(&dir).map_err(|err| Unmeasured::Broken(err.to_string()))?;
            let settings = format!("{{\"autoMode\":{{\"allow\":[\"{ONLY_ENTRY}\"]}}}}\n");
            fs::write(dir.join("settings.json"), settings)
                .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            let effective =
                auto_mode_allow(harness, launcher, "config").map_err(Unmeasured::Broken)?;
            Ok(effective == [ONLY_ENTRY])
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
