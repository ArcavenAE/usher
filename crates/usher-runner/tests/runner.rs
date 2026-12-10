//! The real Runner (AD-15, option A): it refuses a command outside the allowed
//! invocations before it spawns, starts the child without a shell, hands the child a
//! cleared environment plus a named allowlist and the caller's pairs, and returns the
//! exit status and standard output.
//!
//! The spawn tests put stub `brew` and `mise` scripts first on the child's PATH inside a
//! `usher-testkit` scratch home, so no real installer runs. The environment the runner
//! inherits is passed in by the test, because a test cannot set variables in its own
//! process (every usher crate forbids unsafe code).

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use usher_core::{Installer, Runner, allowed_invocations, query_env};
use usher_runner::{ENV_ALLOWLIST, ProcessRunner, is_allowed};
use usher_testkit::ScratchHome;

/// Writing an executable and then forking while another thread holds it open for
/// writing can fail with "Text file busy", so every test that writes a stub and spawns
/// takes this lock for its whole body.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

fn spawn_lock() -> MutexGuard<'static, ()> {
    SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The names a shell adds to the environment of a script it runs, which are not the
/// runner's doing.
const SHELL_ADDED: [&str; 4] = ["PWD", "SHLVL", "_", "OLDPWD"];

struct Rig {
    scratch: ScratchHome,
    bin: PathBuf,
}

impl Rig {
    fn new() -> Self {
        let scratch = ScratchHome::new().expect("a scratch home");
        let bin = scratch.root().join("bin");
        fs::create_dir_all(&bin).expect("a stub bin directory");
        Self { scratch, bin }
    }

    /// Writes an executable `/bin/sh` script named `name` into the stub directory.
    fn stub(&self, name: &str, body: &str) {
        let path = self.bin.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a stub script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("an executable");
    }

    fn marker(&self) -> PathBuf {
        self.scratch.root().join("marker")
    }

    /// The environment the runner inherits: the stub directory first on PATH, then the
    /// system directories the stub scripts need, and the scratch home.
    fn parent_env(&self) -> Vec<(String, String)> {
        vec![
            (
                "PATH".to_string(),
                format!("{}:/usr/bin:/bin", self.bin.display()),
            ),
            ("HOME".to_string(), path_text(self.scratch.home())),
            ("TMPDIR".to_string(), path_text(self.scratch.tmp())),
        ]
    }

    fn runner(&self) -> ProcessRunner {
        ProcessRunner::with_parent_environment(self.parent_env())
    }
}

fn path_text(path: &Path) -> String {
    path.to_str().expect("a UTF-8 scratch path").to_string()
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

// ---- the allow check: which argv may run ----

#[test]
fn the_brew_entry_matches_exactly() {
    assert!(is_allowed(&["brew", "outdated", "--json=v2"]));
    for argv in [
        &["brew", "outdated", "--json=v2", "--verbose"][..],
        &["brew", "outdated", "--json=v2", "jq"],
        &["brew", "outdated"],
        &["brew", "outdated", "--json"],
        &["brew", "install", "jq"],
        &["brew", "update"],
        &["brew"],
        &["Brew", "outdated", "--json=v2"],
        &["/opt/homebrew/bin/brew", "outdated", "--json=v2"],
    ] {
        assert!(!is_allowed(argv), "{argv:?} must be refused");
    }
}

#[test]
fn the_mise_entry_matches_its_fixed_prefix_plus_exactly_one_argument() {
    // A dash inside a name is not a leading dash: a rule that refused any argument
    // holding a dash would turn away real tools such as `cargo-binstall`.
    for tool in [
        "go",
        "core:go",
        "node",
        "aqua:BurntSushi/ripgrep",
        "cargo-binstall",
        "aqua:cargo-bins/cargo-binstall",
        "a-",
    ] {
        assert!(
            is_allowed(&["mise", "latest", tool]),
            "`mise latest {tool}` is the allowed query"
        );
    }
    for argv in [
        &["mise", "latest"][..],
        &["mise", "latest", "go", "node"],
        &["mise", "latest", ""],
        &["mise", "use", "go"],
        &["mise", "upgrade", "go"],
        &["mise", "outdated", "--json"],
        &["mise", "install", "go"],
        &["mise"],
        &["Mise", "latest", "go"],
        &["/usr/local/bin/mise", "latest", "go"],
    ] {
        assert!(!is_allowed(argv), "{argv:?} must be refused");
    }
}

#[test]
fn the_one_mise_argument_cannot_be_an_option() {
    // The rule is "starts with -", so the list holds real mise options and strings that
    // are no mise option at all. A rule that refused only a known list would pass the
    // first group and fail the second.
    for option in [
        "-h",
        "--help",
        "--version",
        "-q",
        "--raw",
        "-go",
        "--x",
        "-",
        "--",
        "-1",
        "-=",
        "--=x",
    ] {
        assert!(
            !is_allowed(&["mise", "latest", option]),
            "`mise latest {option}` would hand an option to mise, not a tool name"
        );
    }
}

#[test]
fn nothing_outside_the_allowed_invocations_is_allowed() {
    let table = allowed_invocations();
    assert!(!table.is_empty(), "the allowed invocations name something");
    // Each entry in the table is reachable: the entry itself or the entry plus one
    // argument is allowed, so the runner's rule has not drifted from the table.
    let mut reachable = 0;
    for entry in table {
        let plus_one: Vec<&str> = entry.iter().copied().chain(["go"]).collect();
        if is_allowed(entry) || is_allowed(&plus_one) {
            reachable += 1;
        }
    }
    assert_eq!(
        reachable,
        table.len(),
        "every allowed invocation must be runnable"
    );
    for argv in [
        &[][..],
        &["sh", "-c", "true"],
        &["git", "clone", "x"],
        &["uv", "tool", "install", "x"],
        &["npm", "install", "x"],
        &["sideshow", "install", "x"],
        &["rm", "-rf", "x"],
    ] {
        assert!(!is_allowed(argv), "{argv:?} is outside the table");
    }
}

#[test]
fn a_refused_argv_is_not_spawned_and_the_error_names_it() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    let marker = rig.marker();
    for name in ["brew", "mise"] {
        rig.stub(name, &format!("touch '{}'\necho ran", marker.display()));
    }
    let runner = rig.runner();
    for argv in [
        &["brew", "install", "jq"][..],
        &["brew", "outdated", "--json=v2", "extra"],
        &["mise", "use", "go"],
        &["mise", "latest", "go", "node"],
        &["mise", "latest", "--help"],
        &["mise", "latest", "-go"],
        &["mise", "latest", "--x"],
        &["mise", "latest", "-"],
    ] {
        let err = runner
            .run(argv, &[])
            .expect_err("an argv outside the allowed invocations is refused");
        assert!(
            err.contains(&argv.join(" ")),
            "the error must name the refused command `{}`: {err}",
            argv.join(" ")
        );
        assert!(
            err.contains("not allowed"),
            "the error must say the command is not allowed: {err}"
        );
        assert!(
            !marker.exists(),
            "`{}` reached a child process before it was refused",
            argv.join(" ")
        );
    }
}

// ---- no shell ----

#[test]
fn a_metacharacter_argument_reaches_the_child_as_one_literal_argument() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    let marker = rig.marker();
    rig.stub(
        "mise",
        "printf '%s\\n' \"$#\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done",
    );
    let runner = rig.runner();
    let marker_path = marker.display();
    let arguments = [
        format!("go; touch {marker_path}"),
        format!("$(touch {marker_path})"),
        format!("`touch {marker_path}`"),
        format!("go && touch {marker_path}"),
        format!("go | touch {marker_path}"),
        format!("go > {marker_path}"),
        "two words".to_string(),
        "'quoted'".to_string(),
        "\"double\"".to_string(),
        "$HOME".to_string(),
        "*".to_string(),
    ];
    for argument in &arguments {
        let out = runner
            .run(&["mise", "latest", argument], &[])
            .unwrap_or_else(|e| panic!("`mise latest {argument}` is an allowed shape: {e}"));
        assert_eq!(out.status, 0, "{argument}");
        assert_eq!(
            out.stdout,
            format!("2\nlatest\n{argument}\n"),
            "the child must see exactly two arguments, the second as typed"
        );
        assert!(
            !marker.exists(),
            "a shell ran part of `{argument}`: the marker file exists"
        );
    }
}

// ---- the environment ----

#[test]
fn the_allowlist_is_the_named_set_and_names_no_credential() {
    assert_eq!(
        ENV_ALLOWLIST,
        [
            "HOME",
            "PATH",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "HOMEBREW_REPOSITORY",
            "HOMEBREW_PREFIX",
            "HOMEBREW_CACHE",
            "MISE_DATA_DIR",
            "MISE_CACHE_DIR",
            "MISE_STATE_DIR"
        ],
        "a change to the allowlist is a change to this test, and to the PR's reasons"
    );
    for name in ENV_ALLOWLIST {
        let upper = name.to_ascii_uppercase();
        for word in ["TOKEN", "SECRET", "PASSWORD", "KEY", "CREDENTIAL"] {
            assert!(
                !upper.contains(word),
                "`{name}` looks like a credential name"
            );
        }
    }
}

#[test]
fn the_child_sees_a_cleared_environment_plus_the_allowlist_and_the_query_pairs() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    rig.stub("brew", "exec /usr/bin/env");
    let mut parent = rig.parent_env();
    parent.extend([
        pair("XDG_CACHE_HOME", "/xdg/cache"),
        pair("XDG_CONFIG_HOME", "/xdg/config"),
        pair("XDG_DATA_HOME", "/xdg/data"),
        pair("XDG_STATE_HOME", "/xdg/state"),
        pair("HOMEBREW_REPOSITORY", "/brew/repo"),
        pair("HOMEBREW_PREFIX", "/brew"),
        pair("HOMEBREW_CACHE", "/brew/cache"),
        pair("MISE_DATA_DIR", "/mise/data"),
        pair("MISE_CACHE_DIR", "/mise/cache"),
        pair("MISE_STATE_DIR", "/mise/state"),
        pair("GITHUB_TOKEN", "ghp_secret"),
        pair("AWS_SECRET_ACCESS_KEY", "aws_secret"),
        pair("HOMEBREW_GITHUB_API_TOKEN", "brew_secret"),
        pair("LD_PRELOAD", "/evil.so"),
        pair("DYLD_INSERT_LIBRARIES", "/evil.dylib"),
        pair("MISE_OFFLINE", "1"),
        pair("HTTPS_PROXY", "http://user:pass@proxy"),
    ]);
    let runner = ProcessRunner::with_parent_environment(parent.clone());
    let query = query_env(Installer::Brew);
    assert!(
        !query.is_empty(),
        "brew's query environment names something"
    );
    // The stub is `env`, which prints the child's whole environment.
    let out = runner
        .run(&["brew", "outdated", "--json=v2"], query)
        .expect("the brew query is allowed");
    let seen: Vec<(String, String)> = out
        .stdout
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| !SHELL_ADDED.contains(name))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let mut expected: Vec<(String, String)> = parent
        .iter()
        .filter(|(name, _)| ENV_ALLOWLIST.contains(&name.as_str()))
        .cloned()
        .collect();
    expected.extend(query.iter().map(|(n, v)| (n.to_string(), v.to_string())));
    let mut seen_sorted = seen.clone();
    seen_sorted.sort();
    expected.sort();
    assert_eq!(
        seen_sorted, expected,
        "the child's environment is the allowlisted names found in the parent, plus the query pairs"
    );
    assert!(
        seen.iter().any(|(name, _)| name == "PATH"),
        "the child must keep PATH so it finds its own tools: {seen:?}"
    );
    // `expected` is built from `ENV_ALLOWLIST`, so a name dropped from the list would drop out of
    // both sides; each named variable is checked against the value the parent held.
    for (name, value) in [
        ("XDG_CONFIG_HOME", "/xdg/config"),
        ("XDG_DATA_HOME", "/xdg/data"),
    ] {
        assert!(
            seen.iter().any(|(n, v)| n == name && v == value),
            "`{name}` set in the parent must reach the child as `{value}`: {seen:?}"
        );
    }
    for name in [
        "GITHUB_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "HOMEBREW_GITHUB_API_TOKEN",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "MISE_OFFLINE",
        "HTTPS_PROXY",
    ] {
        assert!(
            !seen.iter().any(|(n, _)| n == name),
            "`{name}` must not reach the child: {seen:?}"
        );
    }
}

#[test]
fn an_allowlisted_name_missing_from_the_parent_is_left_unset() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    rig.stub("brew", "exec /usr/bin/env");
    let runner = rig.runner();
    let out = runner
        .run(&["brew", "outdated", "--json=v2"], &[])
        .expect("the brew query is allowed");
    assert!(
        out.stdout.lines().any(|l| l.starts_with("PATH=")),
        "the child has PATH: {}",
        out.stdout
    );
    for name in ENV_ALLOWLIST
        .iter()
        .filter(|name| !["HOME", "PATH", "TMPDIR"].contains(name))
    {
        assert!(
            !out.stdout.contains(&format!("{name}=")),
            "`{name}` was not in the parent, so the child must not carry an empty copy: {}",
            out.stdout
        );
    }
}

#[test]
fn a_query_pair_wins_over_an_inherited_value_of_the_same_name() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    rig.stub("brew", "printf '%s\\n' \"$TMPDIR\"");
    let runner = rig.runner();
    let out = runner
        .run(
            &["brew", "outdated", "--json=v2"],
            &[("TMPDIR", "/query/tmp")],
        )
        .expect("the brew query is allowed");
    assert_eq!(out.stdout, "/query/tmp\n");
}

// ---- the result ----

#[test]
fn exit_status_and_standard_output_come_back_and_standard_error_does_not() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    rig.stub("brew", "echo '{\"formulae\":[]}'\necho oops >&2\nexit 3");
    rig.stub("mise", "printf '1.23.4\\n'");
    let runner = rig.runner();
    let failed = runner
        .run(&["brew", "outdated", "--json=v2"], &[])
        .expect("a command that ran and failed is a result, not an error");
    assert_eq!(failed.status, 3);
    assert_eq!(failed.stdout, "{\"formulae\":[]}\n");
    let ok = runner
        .run(&["mise", "latest", "go"], &[])
        .expect("the mise query is allowed");
    assert_eq!(ok.status, 0);
    assert_eq!(ok.stdout, "1.23.4\n");
}

#[test]
fn the_child_gets_no_standard_input() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    rig.stub(
        "brew",
        "if read line; then echo got-input; else echo end-of-input; fi",
    );
    let out = rig
        .runner()
        .run(&["brew", "outdated", "--json=v2"], &[])
        .expect("the brew query is allowed");
    assert_eq!(out.stdout, "end-of-input\n");
}

#[test]
fn a_command_that_cannot_start_is_an_error_naming_the_command() {
    let _lock = spawn_lock();
    let rig = Rig::new();
    // No stub named `brew` exists, and the child's PATH holds only the empty stub dir.
    let runner = ProcessRunner::with_parent_environment(vec![pair("PATH", &path_text(&rig.bin))]);
    let err = runner
        .run(&["brew", "outdated", "--json=v2"], &[])
        .expect_err("a missing installer cannot run");
    assert!(
        err.contains("brew"),
        "the error must name the command that could not start: {err}"
    );
}
