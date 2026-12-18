//! The codex `approval_policy = "untrusted"` probe. The control writes a valid
//! value (`on-request`) to the scratch codex config and needs `codex debug
//! prompt-input` to exit 0 with no complaint. The claim writes `"untrusted"`
//! and holds when the same command exits nonzero and stderr says that value is
//! no longer supported. A fake `codex` stands in for the harness.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::codex_approval_policy::probe_on,
};
use usher_testkit::ScratchHome;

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

fn today() -> Date {
    Date::new(2026, 12, 10).expect("a real date")
}

/// What the fake `codex` gets wrong, one at a time.
#[derive(Default, Clone, Copy)]
struct Flaw {
    /// Prints the complaint for `untrusted` but exits 0.
    exits_zero: bool,
    /// Exits 1 for `untrusted` and prints nothing.
    silent_failure: bool,
    /// Complains about `never` instead of `untrusted`.
    wrong_value: bool,
    /// Prints the complaint on stdout only.
    on_stdout_only: bool,
    /// Rejects every value, the valid one too.
    rejects_everything: bool,
    /// Prints the complaint for the valid value, and exits 0.
    complains_when_valid: bool,
    /// Prints the complaint without terminal color codes.
    plain: bool,
    /// Exits 1 with no output for the valid value.
    valid_run_exits_nonzero: bool,
}

/// A `codex` that answers `--version` and, for `debug prompt-input`, reads the
/// `approval_policy` value from `$CODEX_HOME/config.toml` and appends it to
/// `$HOME/runs.log`. As codex 0.160.1 was observed to, it prints `Error
/// loading configuration: approval_policy = "untrusted" is no longer
/// supported; remove this setting` on stderr and exits 1 for `untrusted`.
fn fake_codex(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("codex");
    let shown = if flaw.wrong_value {
        "never"
    } else {
        "untrusted"
    };
    let text = format!(
        "Error loading configuration: approval_policy = \\\"{shown}\\\" is no longer supported; remove this setting"
    );
    let msg = if flaw.plain {
        text
    } else {
        format!("\x1b[31m{text}\x1b[0m")
    };
    let emit = if flaw.on_stdout_only {
        format!("printf '%s\\n' \"{msg}\"")
    } else {
        format!("printf '%s\\n' \"{msg}\" >&2")
    };
    let when_bad = if flaw.rejects_everything {
        "true"
    } else {
        "[ \"$value\" = untrusted ]"
    };
    let code = if flaw.exits_zero { 0 } else { 1 };
    let bad = if flaw.silent_failure {
        format!("exit {code}")
    } else {
        format!("{emit}; exit {code}")
    };
    let valid = if flaw.valid_run_exits_nonzero {
        "exit 1".to_string()
    } else if flaw.complains_when_valid {
        format!("{emit}; exit 0")
    } else {
        "exit 0".to_string()
    };
    let script = r#"#!/bin/sh
case "$1 $2" in
  "--version "*) echo 'codex-cli 0.160.1' ;;
  "debug prompt-input")
    value=$(sed -n 's/^approval_policy *= *"\(.*\)"/\1/p' "$CODEX_HOME/config.toml" 2>/dev/null)
    echo "$value" >> "$HOME/runs.log"
    pwd -P >> "$HOME/cwd.log"
    if @WHEN_BAD@; then
      @BAD@
    fi
    @VALID@ ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    .replace("@WHEN_BAD@", when_bad)
    .replace("@BAD@", &bad)
    .replace("@VALID@", &valid);
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

fn run_probe(scratch: &ScratchHome, flaw: Flaw) -> Result<String, String> {
    let bin = fake_codex(scratch, flaw);
    probe_on(Network::NotDenied, scratch, today(), Some(bin.as_os_str()))
        .map(|fragment| fragment.render())
        .map_err(|err| err.to_string())
}

fn measured(flaw: Flaw) -> (Linked, String) {
    let scratch = linked();
    let rendered = run_probe(&scratch, flaw).expect("a measured result");
    (scratch, rendered)
}

/// A failed result counts only when the claim ran: the probe wrote the
/// `untrusted` value and started the harness with it.
fn assert_claim_ran(scratch: &ScratchHome) {
    let config = fs::read_to_string(scratch.codex_home().join("config.toml"))
        .expect("the probe wrote a codex config");
    assert!(
        config.contains("approval_policy = \"untrusted\""),
        "{config}"
    );
    let runs = fs::read_to_string(scratch.home().join("runs.log")).unwrap_or_default();
    assert!(runs.lines().any(|line| line == "untrusted"), "{runs}");
}

const PASSED: &str =
    r#"{ version = "0.160.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#;

#[test]
fn a_hard_error_for_untrusted_and_a_clean_valid_value_pass_the_probe() {
    let (_scratch, rendered) = measured(Flaw::default());
    assert_eq!(rendered, PASSED);
}

#[test]
fn a_complaint_without_color_codes_passes_too() {
    let (_scratch, rendered) = measured(Flaw {
        plain: true,
        ..Flaw::default()
    });
    assert_eq!(rendered, PASSED);
}

#[test]
fn the_control_runs_a_valid_value_and_then_the_claim_runs_untrusted() {
    let (scratch, _) = measured(Flaw::default());
    let runs = fs::read_to_string(scratch.home().join("runs.log")).unwrap_or_default();
    assert_eq!(runs, "on-request\nuntrusted\n");
    let config = fs::read_to_string(scratch.codex_home().join("config.toml")).unwrap_or_default();
    assert!(
        config.contains("approval_policy = \"untrusted\""),
        "{config}"
    );
    assert!(
        !scratch.codex_home().join("auth.json").exists(),
        "a probe home never holds credentials"
    );
}

#[test]
fn an_exit_of_zero_is_a_failed_result_whatever_stderr_says() {
    let (scratch, rendered) = measured(Flaw {
        exits_zero: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_nonzero_exit_with_no_complaint_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        silent_failure: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_complaint_about_another_value_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        wrong_value: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_complaint_on_stdout_only_does_not_count() {
    let (scratch, rendered) = measured(Flaw {
        on_stdout_only: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_codex_that_rejects_a_valid_value_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            rejects_everything: true,
            ..Flaw::default()
        },
    )
    .expect_err("a codex that rejects every value shows nothing about this one");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_codex_that_complains_about_a_valid_value_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            complains_when_valid: true,
            ..Flaw::default()
        },
    )
    .expect_err("a complaint that is always printed shows nothing");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_control_run_that_exits_nonzero_with_no_complaint_is_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            valid_run_exits_nonzero: true,
            ..Flaw::default()
        },
    )
    .expect_err("a control that fails without a word shows nothing");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn both_runs_start_in_the_scratch_project_and_not_in_the_callers_directory() {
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
    let cwds = fs::read_to_string(scratch.home().join("cwd.log")).unwrap_or_default();
    assert_eq!(cwds, format!("{canonical}\n{canonical}\n"));
}
