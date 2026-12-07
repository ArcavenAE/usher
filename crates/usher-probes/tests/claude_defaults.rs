//! The `"$defaults"` probe: the control reads the built-in allow rules, the
//! claim writes a one-entry allow list without `"$defaults"` and reads what
//! Claude Code reports as in effect. A fake `claude` stands in for the harness.

use std::{ffi::OsStr, fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::claude_defaults::{allow_rules, probe_on},
    run::Unmeasured,
};
use usher_testkit::ScratchHome;

fn today() -> Date {
    Date::new(2026, 12, 6).expect("a real date")
}

fn rules(n: usize) -> String {
    let items: Vec<String> = (0..n).map(|i| format!("\"built-in {i}\"")).collect();
    format!("[{}]", items.join(","))
}

/// A `claude` that prints `defaults_n` built-in allow rules for
/// `auto-mode defaults`. For `auto-mode config` it prints the one entry the
/// settings file holds when the file has no `$defaults`, and the built-ins
/// plus the entry when it has.
fn fake_claude(scratch: &ScratchHome, version: &str, defaults_n: usize) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("claude");
    let script = format!(
        r#"#!/bin/sh
case "$1 $2" in
  "--version "*) echo '{version} (Claude Code)' ;;
  "auto-mode defaults") echo '{{"environment":[],"allow":{defaults}}}' ;;
  "auto-mode config")
    f="$HOME/.claude/settings.json"
    if [ ! -f "$f" ]; then echo '{{"environment":[],"allow":{defaults}}}'; exit 0; fi
    if grep -q 'defaults' "$f"; then
      echo '{{"environment":[],"allow":{spliced}}}'
    else
      echo '{{"environment":[],"allow":["only-this"]}}'
    fi ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#,
        defaults = rules(defaults_n),
        spliced = rules(defaults_n + 1),
    );
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

/// Starts the fake `claude` on a host taken not to deny the network, so no
/// start nests a sandbox and the tests reach their assertions under any outer
/// profile.
fn run_probe(scratch: &ScratchHome, bin: &OsStr) -> Result<String, String> {
    probe_on(Network::NotDenied, scratch, today(), Some(bin))
        .map(|f| f.render())
        .map_err(|e| e.to_string())
}

#[test]
fn the_built_in_rules_are_replaced_by_the_one_set_and_the_probe_passes() {
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = fake_claude(&scratch, "2.1.337", 16);
    let rendered = run_probe(&scratch, bin.as_os_str()).expect("a measured result");
    assert_eq!(
        rendered,
        r#"{ version = "2.1.337", outcome = "passed", date = 2026-12-06, network = "not denied" }"#
    );
}

#[test]
fn a_claude_that_splices_the_built_ins_back_in_is_a_failed_result() {
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    // A claude that ignores the omission and keeps the built-ins plus the entry.
    let script = format!(
        "#!/bin/sh\ncase \"$1 $2\" in\n  \"--version \"*) echo '2.1.400 (Claude Code)' ;;\n  \"auto-mode defaults\") echo '{{\"allow\":{}}}' ;;\n  \"auto-mode config\") echo '{{\"allow\":{}}}' ;;\nesac\n",
        rules(16),
        rules(17)
    );
    let path = bin.join("claude");
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    let rendered = run_probe(&scratch, bin.as_os_str()).expect("a measured result");
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert!(rendered.contains(r#"version = "2.1.400""#), "{rendered}");
    // The result must come from a claim that wrote its one-entry settings.
    assert!(
        scratch.home().join(".claude/settings.json").is_file(),
        "the claim wrote no user settings file"
    );
}

#[test]
fn a_control_with_one_built_in_rule_is_not_run_and_never_a_refutation() {
    let scratch = ScratchHome::new().expect("scratch home");
    // One built-in rule cannot show a replacement: the control must fail.
    let bin = fake_claude(&scratch, "2.1.337", 1);
    let err = match run_probe(&scratch, bin.as_os_str()) {
        Err(err) => err,
        Ok(measured) => {
            panic!("a control with one built-in rule must not be measured, got {measured}")
        }
    };
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn the_claim_writes_its_settings_under_the_scratch_home_only() {
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = fake_claude(&scratch, "2.1.337", 16);
    run_probe(&scratch, bin.as_os_str()).expect("a measured result");
    let settings = scratch.home().join(".claude/settings.json");
    assert!(
        settings.is_file(),
        "the claim wrote no user settings file in the scratch home"
    );
    let written = fs::read_to_string(&settings).expect("the settings file is readable");
    assert!(written.contains("only-this"), "{written}");
    assert!(!written.contains("$defaults"), "{written}");
}

#[test]
fn allow_rules_reads_the_allow_array_in_order() {
    let json = r#"{"environment":["e"],"allow":["a","b c"],"soft_deny":["x"]}"#;
    assert_eq!(
        allow_rules(json),
        Ok(vec!["a".to_string(), "b c".to_string()])
    );
}

#[test]
fn allow_rules_refuses_text_that_is_not_json_or_has_no_allow_array() {
    assert!(allow_rules("not json").is_err());
    assert!(allow_rules(r#"{"environment":[]}"#).is_err());
    assert!(allow_rules(r#"{"allow":"a"}"#).is_err());
    assert!(allow_rules(r#"{"allow":[1]}"#).is_err());
}

#[test]
fn the_unmeasured_kinds_stay_distinct_for_this_probe() {
    // A control failure is Broken, never NeedsCredentials or NeedsNetwork.
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = fake_claude(&scratch, "2.1.337", 1);
    let err = match probe_on(Network::NotDenied, &scratch, today(), Some(bin.as_os_str())) {
        Err(err) => err,
        Ok(fragment) => panic!(
            "a failed control must be unmeasured, got {}",
            fragment.render()
        ),
    };
    assert!(matches!(err.kind(), Unmeasured::Broken(_)), "{err}");
    assert!(err.reason().starts_with("the control failed"), "{err}");
}
