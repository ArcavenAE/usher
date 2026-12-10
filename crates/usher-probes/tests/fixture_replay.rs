//! The claude and goose unknown-key probes against recorded real output. A
//! replay fake stands in for the harness: it prints the recorded `.stdout`,
//! `.stderr` and exit code of the fixture that matches the config the probe
//! wrote, so the probes' own match rules meet the real tools' text. Two
//! negatives feed a claim run the transcript of the wrong file, which must
//! read as failed. Only what the probes match is asserted; whole dumps are
//! never compared, because goose reorders its extensions between runs.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::{claude_unknown_key, goose_unknown_key},
};
use usher_testkit::ScratchHome;

fn today() -> Date {
    Date::new(2026, 12, 10).expect("a real date")
}

/// A scratch home built under a symlinked base, so its literal path and its
/// canonical path differ on every host. The inner home drops first.
struct Linked {
    inner: ScratchHome,
    _outer: ScratchHome,
}

impl std::ops::Deref for Linked {
    type Target = ScratchHome;
    fn deref(&self) -> &ScratchHome {
        &self.inner
    }
}

fn linked() -> Linked {
    let outer = ScratchHome::new().expect("outer scratch home");
    let real = outer.root().join("real");
    let link = outer.root().join("link");
    fs::create_dir(&real).expect("real base");
    std::os::unix::fs::symlink(&real, &link).expect("symlinked base");
    let inner = ScratchHome::new_in(&link).expect("scratch home under the symlinked base");
    Linked {
        inner,
        _outer: outer,
    }
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A fake that answers `--version` and, for `subcommand`, prints the recorded
/// stdout and stderr of the fixture whose name `pick` leaves in `$name`, and
/// exits with the recorded code.
fn replay_fake(
    scratch: &ScratchHome,
    binary: &str,
    version: &str,
    subcommand: &str,
    pick: &str,
) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join(binary);
    let script = format!(
        r#"#!/bin/sh
case "$1" in
  --version) echo '{version}' ;;
  {subcommand})
    {pick}
    d="{fix}"
    cat "$d/$name.stdout"
    cat "$d/$name.stderr" >&2
    echo "$name" >> "$HOME/runs.log"
    exit "$(cat "$d/$name.exit")" ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#,
        fix = fixtures().display(),
    );
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

/// The fixture name a claude doctor run is served: by the settings file the
/// probe wrote, with `claim_gets` replacing the unknown-key run's transcript.
fn claude_bin(scratch: &ScratchHome, claim_gets: &str) -> PathBuf {
    let pick = format!(
        r#"f="$HOME/.claude/settings.json"
    name=claude-valid
    grep -q 'Bash((' "$f" && name=claude-invalid-rule
    grep -q 'zzzUnknownKey' "$f" && name={claim_gets}"#
    );
    replay_fake(scratch, "claude", "2.1.341 (Claude Code)", "doctor", &pick)
}

fn goose_bin(scratch: &ScratchHome, claim_gets: &str) -> PathBuf {
    let pick = format!(
        r#"f="$HOME/.config/goose/config.yaml"
    name=goose-known
    grep -q 'zzz_unknown_key' "$f" && name={claim_gets}"#
    );
    replay_fake(scratch, "goose", "1.59.1", "info", &pick)
}

/// The fixture names the fake served, in order, one per run.
fn served(scratch: &ScratchHome) -> Vec<String> {
    fs::read_to_string(scratch.home().join("runs.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn claude_runs(claim_gets: &str) -> (String, Vec<String>) {
    let scratch = linked();
    let bin = claude_bin(&scratch, claim_gets);
    let rendered =
        claude_unknown_key::probe_on(Network::NotDenied, &scratch, today(), Some(bin.as_os_str()))
            .map(|fragment| fragment.render())
            .unwrap_or_else(|err| err.to_string());
    (rendered, served(&scratch))
}

fn goose_runs(claim_gets: &str) -> (String, Vec<String>) {
    let scratch = linked();
    let bin = goose_bin(&scratch, claim_gets);
    let rendered =
        goose_unknown_key::probe_on(Network::NotDenied, &scratch, today(), Some(bin.as_os_str()))
            .map(|fragment| fragment.render())
            .unwrap_or_else(|err| err.to_string());
    (rendered, served(&scratch))
}

fn claude(claim_gets: &str) -> String {
    claude_runs(claim_gets).0
}

fn goose(claim_gets: &str) -> String {
    goose_runs(claim_gets).0
}

#[test]
fn the_recorded_claude_doctor_runs_read_as_passed() {
    let (rendered, runs) = claude_runs("claude-unknown-key");
    assert_eq!(
        rendered,
        r#"{ version = "2.1.341", outcome = "passed", date = 2026-12-10, network = "not denied" }"#
    );
    assert_eq!(
        runs,
        ["claude-valid", "claude-invalid-rule", "claude-unknown-key"],
        "the two controls run first and the claim runs once"
    );
}

#[test]
fn the_recorded_goose_info_runs_read_as_passed() {
    let (rendered, runs) = goose_runs("goose-unknown-key");
    assert_eq!(
        rendered,
        r#"{ version = "1.59.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#
    );
    assert_eq!(
        runs,
        ["goose-known", "goose-unknown-key"],
        "the control runs first and the claim runs once"
    );
}

#[test]
fn a_claude_claim_fed_the_invalid_rule_transcript_reads_as_failed() {
    let rendered = claude("claude-invalid-rule");
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
}

#[test]
fn a_goose_claim_fed_the_known_keys_transcript_reads_as_failed() {
    let rendered = goose("goose-known");
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
}
