//! The goose unknown-key probe. The control writes a config with the known
//! keys `GOOSE_PROVIDER` and `GOOSE_MODEL` and needs `goose info -v` to exit 0
//! and echo them in its configuration dump, which shows goose reads the file.
//! The claim adds an unknown key and holds when the same command exits 0,
//! echoes that key once as `zzz_unknown_key: 1`, and mentions it nowhere else
//! on either stream. A fake `goose` stands in for the harness.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::goose_unknown_key::probe_on,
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

/// What the fake `goose` gets wrong, one at a time.
#[derive(Default, Clone, Copy)]
struct Flaw {
    /// Prints a warning line naming the unknown key.
    warns_on_unknown: bool,
    /// Names the unknown key on stderr.
    names_unknown_on_stderr: bool,
    /// Does not echo the unknown key at all.
    drops_unknown: bool,
    /// Echoes the unknown key twice.
    echoes_unknown_twice: bool,
    /// Never echoes the known keys.
    never_echoes_known: bool,
    /// Prints the configuration dump on stderr, not stdout.
    dump_on_stderr_only: bool,
    /// Prints an unrelated warning on stderr, naming no key, in the
    /// unknown-key run only.
    generic_warning_on_unknown_run: bool,
    /// Prints the same unrelated line on stderr in both runs.
    noise_on_both_runs: bool,
    /// Exits 1 for the known-keys file, with nothing else different.
    known_run_exits_nonzero: bool,
    /// Exits 1 for the unknown-key file, with nothing else different.
    claim_run_exits_nonzero: bool,
}

/// A `goose` that answers `--version` and, for `info -v`, prints a header, a
/// paths block, a `goose Configuration:` dump of the keys in
/// `$HOME/.config/goose/config.yaml` (known keys first, then a block of
/// extensions, then any other key, echoed as goose 1.59.1 was observed to) and
/// exits 0. Each run appends `<kind> <cwd>` to `$HOME/runs.log`, where kind is
/// `known` or `unknown-key`.
fn fake_goose(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("goose");
    let dump_out = if flaw.dump_on_stderr_only { " >&2" } else { "" };
    let known = if flaw.never_echoes_known {
        ":".to_string()
    } else {
        format!("{{ echo '  GOOSE_MODEL: gpt-4o'; echo '  GOOSE_PROVIDER: openai'; }}{dump_out}")
    };
    let unknown_echo = if flaw.drops_unknown {
        ":".to_string()
    } else if flaw.echoes_unknown_twice {
        format!("{{ echo '  zzz_unknown_key: 1'; echo '  zzz_unknown_key: 1'; }}{dump_out}")
    } else {
        format!("echo '  zzz_unknown_key: 1'{dump_out}")
    };
    let warn = if flaw.warns_on_unknown {
        "echo 'warning: unknown config key zzz_unknown_key was ignored'"
    } else if flaw.names_unknown_on_stderr {
        "echo 'unknown key zzz_unknown_key' >&2"
    } else {
        ":"
    };
    let generic = if flaw.generic_warning_on_unknown_run {
        "echo 'warning: the config has unknown keys' >&2"
    } else {
        ":"
    };
    let noise = if flaw.noise_on_both_runs {
        "echo 'note: telemetry is disabled' >&2"
    } else {
        ":"
    };
    let exit = format!(
        "case \"$kind\" in known) {k} ;; unknown-key) {u} ;; esac",
        k = if flaw.known_run_exits_nonzero {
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
case "$1 $2" in
  "--version "*) echo '1.59.1' ;;
  "info -v")
    f="$HOME/.config/goose/config.yaml"
    kind=known
    grep -q 'zzz_unknown_key' "$f" 2>/dev/null && kind=unknown-key
    echo "$kind $(pwd -P)" >> "$HOME/runs.log"
    @NOISE@
    echo 'goose Version:'
    echo '  Version:                  1.59.1'
    echo 'goose Configuration:'
    @KNOWN@
    echo '  extensions:'
    echo '    skills:'
    echo '      enabled: true'
    if [ "$kind" = unknown-key ]; then
      @UNKNOWN@
      @WARN@
      @GENERIC@
    fi
    @EXIT@
    exit 0 ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    .replace("@KNOWN@", &known)
    .replace("@UNKNOWN@", &unknown_echo)
    .replace("@WARN@", warn)
    .replace("@GENERIC@", generic)
    .replace("@NOISE@", noise)
    .replace("@EXIT@", &exit);
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

fn run_probe(scratch: &ScratchHome, flaw: Flaw) -> Result<String, String> {
    let bin = fake_goose(scratch, flaw);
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

/// A failed result counts only when the claim ran.
fn assert_claim_ran(scratch: &ScratchHome) {
    let config = fs::read_to_string(scratch.home().join(".config/goose/config.yaml"))
        .expect("the probe wrote a goose config");
    assert!(config.contains("zzz_unknown_key: 1"), "{config}");
    assert!(
        runs(scratch)
            .iter()
            .any(|run| run.starts_with("unknown-key ")),
        "{:?}",
        runs(scratch)
    );
}

const PASSED: &str =
    r#"{ version = "1.59.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#;

#[test]
fn an_echoed_unknown_key_with_no_warning_and_a_working_control_pass_the_probe() {
    let (_scratch, rendered) = measured(Flaw::default());
    assert_eq!(rendered, PASSED);
}

#[test]
fn info_runs_with_the_known_keys_and_then_with_the_unknown_key_in_the_scratch_project() {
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
            format!("known {canonical}"),
            format!("unknown-key {canonical}")
        ]
    );
    let config = fs::read_to_string(scratch.home().join(".config/goose/config.yaml"))
        .expect("the probe wrote a goose config");
    for line in [
        "GOOSE_PROVIDER: openai",
        "GOOSE_MODEL: gpt-4o",
        "zzz_unknown_key: 1",
    ] {
        assert!(config.contains(line), "{line} missing from {config}");
    }
}

#[test]
fn a_warning_that_names_the_unknown_key_is_a_failed_result() {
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
fn a_dropped_or_doubled_echo_of_the_unknown_key_is_a_failed_result() {
    for flaw in [
        Flaw {
            drops_unknown: true,
            ..Flaw::default()
        },
        Flaw {
            echoes_unknown_twice: true,
            ..Flaw::default()
        },
    ] {
        let (scratch, rendered) = measured(flaw);
        assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
        assert_claim_ran(&scratch);
    }
}

#[test]
fn a_goose_that_does_not_echo_the_known_keys_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            never_echoes_known: true,
            ..Flaw::default()
        },
    )
    .expect_err("an instrument that does not show the config proves no silence");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_dump_printed_on_stderr_only_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            dump_on_stderr_only: true,
            ..Flaw::default()
        },
    )
    .expect_err("the dump is read from stdout");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn each_run_that_exits_nonzero_is_not_run_and_only_its_own_run_fails() {
    for (flaw, control) in [
        (
            Flaw {
                known_run_exits_nonzero: true,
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
        let err = run_probe(&scratch, flaw).expect_err("a failed info is not a measurement");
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
fn a_generic_warning_on_stderr_in_the_claim_run_only_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        generic_warning_on_unknown_run: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn stderr_noise_that_both_runs_share_is_tolerated() {
    let (_scratch, rendered) = measured(Flaw {
        noise_on_both_runs: true,
        ..Flaw::default()
    });
    assert_eq!(rendered, PASSED);
}
