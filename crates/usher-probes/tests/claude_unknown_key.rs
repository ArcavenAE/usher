//! The Claude Code unknown-key probe. Two controls run `claude doctor` in a
//! scratch project: a valid settings file must give no "Invalid settings"
//! section, and a settings file with the invalid permission rule `Bash((` must
//! give the section with a "was skipped" line, which shows the instrument
//! reports a problem. The claim adds an unknown top-level key and holds when
//! doctor exits 0, prints no "Invalid settings" section and names the key
//! nowhere. A fake `claude` stands in for the harness.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::claude_unknown_key::probe_on,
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

/// What the fake `claude` gets wrong, one at a time.
#[derive(Default, Clone, Copy)]
struct Flaw {
    /// Prints the Invalid settings section for the unknown key.
    warns_on_unknown: bool,
    /// Names the unknown key on stderr, with no section.
    names_unknown_on_stderr: bool,
    /// Never reports the invalid rule.
    never_warns: bool,
    /// Prints the Invalid settings header for the invalid rule but no
    /// "was skipped" line.
    section_without_skipped_line: bool,
    /// Prints the invalid-rule report with the header and the skipped line
    /// wrapped in ANSI color codes.
    section_in_color: bool,
    /// Prints the unknown key on stdout, outside any Invalid settings section.
    key_on_stdout_without_section: bool,
    /// Reports a problem for the valid file.
    warns_on_valid: bool,
    /// Prints the invalid-rule report on stderr, not stdout.
    warning_on_stderr_only: bool,
    /// Exits 1 for the valid file, with nothing else different.
    valid_run_exits_nonzero: bool,
    /// Exits 1 for the invalid-rule file, with the report printed.
    invalid_rule_run_exits_nonzero: bool,
    /// Exits 1 for the unknown-key file, with nothing else different.
    claim_run_exits_nonzero: bool,
}

/// A `claude` that answers `--version` and, for `doctor`, prints a header, the
/// connectivity lines (refused, as under the deny profile) and an unrelated
/// warnings block, then an "Invalid settings" section for the invalid rule
/// `Bash((` in `$HOME/.claude/settings.json`, as Claude Code 2.1.341 was
/// observed to. Each doctor run appends `<kind> <cwd>` to `$HOME/runs.log`,
/// where kind is `valid`, `invalid-rule` or `unknown-key`.
fn fake_claude(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("claude");
    let report = "printf 'Invalid settings\\n- %s/.claude/settings.json \\342\\200\\272 permissions.allow: Invalid permission rule \"Bash((\" was skipped: Malformed Tool(content) rule.\\n' \"$HOME\"";
    let report_out = if flaw.warning_on_stderr_only {
        format!("{report} >&2")
    } else {
        report.to_string()
    };
    let unknown_report = if flaw.warns_on_unknown {
        report.replace("Bash((", "zzzUnknownKey")
    } else if flaw.key_on_stdout_without_section {
        "echo 'unrecognized setting zzzUnknownKey'".to_string()
    } else if flaw.names_unknown_on_stderr {
        "echo 'unknown setting zzzUnknownKey' >&2".to_string()
    } else {
        ":".to_string()
    };
    let invalid_branch = if flaw.never_warns {
        ":".to_string()
    } else if flaw.section_in_color {
        "printf '\\033[1mInvalid settings\\033[0m\\n- \\033[33mInvalid permission rule \"Bash((\" was skipped\\033[0m\\n'".to_string()
    } else if flaw.section_without_skipped_line {
        "echo 'Invalid settings'".to_string()
    } else {
        report_out
    };
    let valid_branch = if flaw.warns_on_valid {
        report.to_string()
    } else {
        ":".to_string()
    };
    let exit = format!(
        "case \"$kind\" in valid) {v} ;; invalid-rule) {i} ;; unknown-key) {u} ;; esac",
        v = if flaw.valid_run_exits_nonzero {
            "exit 1"
        } else {
            ":"
        },
        i = if flaw.invalid_rule_run_exits_nonzero {
            "exit 1"
        } else {
            ":"
        },
        u = if flaw.claim_run_exits_nonzero {
            "exit 1"
        } else {
            ":"
        },
    );
    let script = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.341 (Claude Code)' ;;
  doctor)
    f="$HOME/.claude/settings.json"
    kind=valid
    grep -q 'zzzUnknownKey' "$f" 2>/dev/null && kind=unknown-key
    grep -q 'Bash((' "$f" 2>/dev/null && kind=invalid-rule
    echo "$kind $(pwd -P)" >> "$HOME/runs.log"
    echo 'Claude Code doctor'
    echo 'Running: native (2.1.341)'
    echo '- API (api.anthropic.com): failed after 1 ms: Connection refused (ECONNREFUSED)'
    echo '1 warnings found'
    echo '- Native installation exists but ~/.local/bin is not in your PATH'
    case "$kind" in
      invalid-rule) @INVALID@ ;;
      unknown-key) @UNKNOWN@ ;;
      valid) @VALID@ ;;
    esac
    @EXIT@
    exit 0 ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    .replace("@INVALID@", &invalid_branch)
    .replace("@UNKNOWN@", &unknown_report)
    .replace("@VALID@", &valid_branch)
    .replace("@EXIT@", &exit);
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

fn run_probe(scratch: &ScratchHome, flaw: Flaw) -> Result<String, String> {
    let bin = fake_claude(scratch, flaw);
    probe_on(Network::NotDenied, scratch, today(), Some(bin.as_os_str()))
        .map(|fragment| fragment.render())
        .map_err(|err| err.to_string())
}

fn measured(flaw: Flaw) -> (Linked, String) {
    let scratch = linked();
    let rendered = run_probe(&scratch, flaw).expect("a measured result");
    (scratch, rendered)
}

fn runs(scratch: &ScratchHome) -> Vec<String> {
    fs::read_to_string(scratch.home().join("runs.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// A failed result counts only when the claim ran: the settings file holds the
/// unknown key and doctor ran on it.
fn assert_claim_ran(scratch: &ScratchHome) {
    let settings = fs::read_to_string(scratch.home().join(".claude/settings.json"))
        .expect("the probe wrote a settings file");
    assert!(settings.contains("zzzUnknownKey"), "{settings}");
    assert!(
        runs(scratch)
            .iter()
            .any(|run| run.starts_with("unknown-key ")),
        "{:?}",
        runs(scratch)
    );
}

/// The claim's settings file is the valid file plus the unknown key: it keeps
/// the valid rule and holds no invalid one.
fn assert_claim_file_is_valid_plus_the_key(scratch: &ScratchHome) {
    let settings = fs::read_to_string(scratch.home().join(".claude/settings.json"))
        .expect("the probe wrote a settings file");
    assert!(settings.contains("zzzUnknownKey"), "{settings}");
    assert!(settings.contains("Bash(git status)"), "{settings}");
    assert!(!settings.contains("Bash(("), "{settings}");
}

const PASSED: &str =
    r#"{ version = "2.1.341", outcome = "passed", date = 2026-12-10, network = "not denied" }"#;

#[test]
fn a_silent_unknown_key_and_two_working_controls_pass_the_probe() {
    let (scratch, rendered) = measured(Flaw::default());
    assert_eq!(rendered, PASSED);
    assert_claim_file_is_valid_plus_the_key(&scratch);
}

#[test]
fn doctor_runs_valid_then_invalid_rule_then_unknown_key_in_the_scratch_project() {
    let (scratch, _) = measured(Flaw::default());
    let literal = scratch.root().join("proj");
    let canonical = fs::canonicalize(&literal)
        .expect("the probe created the project directory")
        .display()
        .to_string();
    assert_ne!(
        canonical,
        literal.display().to_string(),
        "control: the scratch root is spelled through a symlink"
    );
    assert_eq!(
        runs(&scratch),
        vec![
            format!("valid {canonical}"),
            format!("invalid-rule {canonical}"),
            format!("unknown-key {canonical}"),
        ]
    );
}

#[test]
fn an_invalid_settings_section_for_the_unknown_key_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        warns_on_unknown: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn naming_the_unknown_key_on_stderr_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        names_unknown_on_stderr: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_doctor_that_never_reports_the_invalid_rule_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            never_warns: true,
            ..Flaw::default()
        },
    )
    .expect_err("an instrument that reports nothing proves no silence");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_report_printed_on_stderr_only_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            warning_on_stderr_only: true,
            ..Flaw::default()
        },
    )
    .expect_err("the report is read from stdout");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_doctor_that_reports_the_valid_file_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            warns_on_valid: true,
            ..Flaw::default()
        },
    )
    .expect_err("a report that is always printed shows nothing");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn each_run_that_exits_nonzero_is_not_run_and_only_its_own_run_fails() {
    for (flaw, control) in [
        (
            Flaw {
                valid_run_exits_nonzero: true,
                ..Flaw::default()
            },
            true,
        ),
        (
            Flaw {
                invalid_rule_run_exits_nonzero: true,
                ..Flaw::default()
            },
            true,
        ),
        (
            Flaw {
                claim_run_exits_nonzero: true,
                ..Flaw::default()
            },
            false,
        ),
    ] {
        let scratch = linked();
        let err = run_probe(&scratch, flaw).expect_err("a crashed doctor is not a measurement");
        assert!(err.starts_with("not run:"), "{err}");
        assert!(err.contains("exited with"), "{err}");
        assert_eq!(
            err.starts_with("not run: the control failed"),
            control,
            "{err}"
        );
    }
}

#[test]
fn a_section_header_without_a_skipped_line_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            section_without_skipped_line: true,
            ..Flaw::default()
        },
    )
    .expect_err("a header alone does not show the rule was reported as skipped");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn the_key_on_stdout_outside_a_section_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        key_on_stdout_without_section: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_report_wrapped_in_color_codes_still_reads_as_passed() {
    let (_scratch, rendered) = measured(Flaw {
        section_in_color: true,
        ..Flaw::default()
    });
    assert_eq!(rendered, PASSED);
}
