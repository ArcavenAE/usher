//! The codex ignored-project-key probe. The control starts `codex app-server`
//! in a trusted project whose config holds no ignored key and needs no
//! "Ignored unsupported project-local config keys" line on stderr. The claim
//! adds `notify` to the project config and holds when stderr carries that line
//! at ERROR level, naming the project's config file and the key. A fake
//! `codex` stands in for the harness.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::codex_ignored_key::probe_on,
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

/// What the fake `codex` gets wrong, one at a time.
#[derive(Default, Clone, Copy)]
struct Flaw {
    /// Logs at WARN, not ERROR.
    warn_level: bool,
    /// Lists `model_provider` as the ignored key, not `notify`.
    wrong_key: bool,
    /// Names a project file other than the probe project's config.
    wrong_file: bool,
    /// Writes the full log line to stdout and nothing to stderr.
    on_stdout_only: bool,
    /// Logs the line in every run, whether or not the config holds a key.
    unconditional: bool,
    /// Logs without terminal color codes.
    plain: bool,
    /// Exits nonzero in the run that holds the ignored key.
    claim_run_exits_nonzero: bool,
    /// Exits nonzero in the run that holds no ignored key.
    control_run_exits_nonzero: bool,
}

/// A `codex` that answers `--version` and, for `app-server` started in a
/// project, reads the project's config once as codex 0.160.1 does: for a
/// trusted project whose `.codex/config.toml` sets `notify` it logs
/// `Ignored unsupported project-local config keys in <file>: notify.` at ERROR
/// on stderr. Trust is the `trust_level` under the `[projects."<key>"]` table
/// keyed by the canonical working directory. Each run in the project appends
/// `<key> <trust> <yes|no>` (the config holds `notify`) to `$HOME/runs.log`.
fn fake_codex(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("codex");
    let level = if flaw.warn_level { "WARN" } else { "ERROR" };
    let key = if flaw.wrong_key {
        "model_provider"
    } else {
        "notify"
    };
    let file = if flaw.wrong_file {
        "/elsewhere/.codex/config.toml".to_string()
    } else {
        "$key/.codex/config.toml".to_string()
    };
    let text = format!(
        "Ignored unsupported project-local config keys in {file}: {key}. If you want these settings to apply, manually set them in your user-level config.toml."
    );
    let line = if flaw.plain {
        format!("2026-12-10T00:00:00.000000Z {level} codex_app_server: {text}")
    } else {
        format!(
            "\x1b[2m2026-12-10T00:00:00.000000Z\x1b[0m \x1b[31m{level}\x1b[0m \x1b[2mcodex_app_server\x1b[0m\x1b[2m:\x1b[0m {text}"
        )
    };
    // The full log line, on stdout only: a probe that reads stdout would
    // report a pass here.
    let emit = if flaw.on_stdout_only {
        format!("printf '%s\\n' \"{line}\"")
    } else {
        format!("printf '%s\\n' \"{line}\" >&2")
    };
    let guard = if flaw.unconditional {
        "true"
    } else {
        "[ \"$trust\" = trusted ] && [ \"$has\" = yes ]"
    };
    let exit = match (flaw.claim_run_exits_nonzero, flaw.control_run_exits_nonzero) {
        (true, _) => "{ [ \"$has\" = yes ] && exit 3; } || :",
        (_, true) => "{ [ \"$has\" = no ] && exit 3; } || :",
        _ => ":",
    };
    let script = r#"#!/bin/sh
case "$1" in
  --version) echo 'codex-cli 0.160.1' ;;
  app-server)
    key="$(pwd -P)"
    trust=$(awk -v k="[projects.\"$key\"]" '$0==k{t=1;next} /^\[/{t=0} t && /^trust_level/{gsub(/.*= *"|".*/,""); print; exit}' "$CODEX_HOME/config.toml" 2>/dev/null)
    has=no
    grep -q '^notify' .codex/config.toml 2>/dev/null && has=yes
    echo "$key $trust $has" >> "$HOME/runs.log"
    if @GUARD@; then
      @EMIT@
    fi
    @EXIT@
    ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    .replace("@GUARD@", guard)
    .replace("@EMIT@", &emit)
    .replace("@EXIT@", exit);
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

/// The project directory as codex keys it: canonical.
fn canonical_project(scratch: &ScratchHome) -> String {
    fs::canonicalize(scratch.root().join("proj"))
        .expect("the probe created the project directory")
        .display()
        .to_string()
}

/// A failed result counts only when the claim ran: the project config holds
/// the ignored key and the project is trusted under its canonical key.
fn assert_claim_ran(scratch: &ScratchHome) {
    let project_config = fs::read_to_string(scratch.root().join("proj/.codex/config.toml"))
        .expect("the claim wrote a project config");
    assert!(project_config.contains("notify"), "{project_config}");
    let config = fs::read_to_string(scratch.codex_home().join("config.toml"))
        .expect("the probe wrote a codex config");
    assert!(
        config.contains(&format!(
            "[projects.\"{}\"]\ntrust_level = \"trusted\"",
            canonical_project(scratch)
        )),
        "{config}"
    );
}

const PASSED: &str =
    r#"{ version = "0.160.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#;

#[test]
fn an_error_line_naming_the_project_file_and_the_key_passes_the_probe() {
    let (_scratch, rendered) = measured(Flaw::default());
    assert_eq!(rendered, PASSED);
}

#[test]
fn a_log_without_color_codes_passes_too() {
    let (_scratch, rendered) = measured(Flaw {
        plain: true,
        ..Flaw::default()
    });
    assert_eq!(rendered, PASSED);
}

#[test]
fn the_control_has_no_ignored_key_and_the_claim_adds_one_in_the_same_trusted_project() {
    let (scratch, _) = measured(Flaw::default());
    let key = canonical_project(&scratch);
    assert_ne!(
        key,
        scratch.root().join("proj").display().to_string(),
        "control: the scratch root is spelled through a symlink"
    );
    let runs = fs::read_to_string(scratch.home().join("runs.log")).unwrap_or_default();
    assert_eq!(
        runs,
        format!("{key} trusted no\n{key} trusted yes\n"),
        "one control run without the key, then one claim run with it, for one canonical key"
    );
}

#[test]
fn a_warn_level_line_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        warn_level: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_line_that_names_another_key_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        wrong_key: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_line_that_names_another_project_file_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        wrong_file: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_warning_on_stdout_only_does_not_count() {
    let (scratch, rendered) = measured(Flaw {
        on_stdout_only: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_codex_that_logs_the_line_without_an_ignored_key_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            unconditional: true,
            ..Flaw::default()
        },
    )
    .expect_err("a line that is always logged shows nothing about the key");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_claim_run_that_exits_nonzero_is_not_run_whatever_it_logged() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            claim_run_exits_nonzero: true,
            ..Flaw::default()
        },
    )
    .expect_err("a crashed app-server's stderr is not a measurement");
    assert!(err.starts_with("not run:"), "{err}");
    assert!(err.contains("exited with"), "{err}");
}

#[test]
fn a_control_run_that_exits_nonzero_is_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            control_run_exits_nonzero: true,
            ..Flaw::default()
        },
    )
    .expect_err("a control that crashed shows nothing");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}
