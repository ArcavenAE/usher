//! Story 2.1, part 3: `usher tools` through `run`, with the real runner and fake `brew`
//! and `mise` scripts as the only programs on `PATH`. Each script writes what it was asked
//! to a log, so a test can see that it ran or did not. Nothing of the host's installers
//! runs and no network is used.

#![allow(
    clippy::disallowed_types,
    reason = "the test runs itself as a child process, never through the runner"
)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use usher_cli::{InventoryEnv, LaunchEnvironment, run};
use usher_knowledge::Platform;
use usher_testkit::ScratchHome;

/// Run by the tests below as a child process with a scratch environment.
#[test]
#[ignore = "run only by the other tests in this file, as a child process"]
fn child_runs_tools() {
    let Some(root) = std::env::var_os("USHER_CHECK_CHILD_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let home = root.join("home");
    let env = InventoryEnv {
        host: "host-1".to_string(),
        user: "alex".to_string(),
        home: home.clone(),
        launch_dir: home.clone(),
        launch: LaunchEnvironment::default(),
        path: None,
        state_dir: root.join("state"),
        now: "2026-12-22T12:00:00Z".to_string(),
        platform: Platform::Linux,
    };
    let out = run(&["tools".to_string()], &env).expect("`usher tools` is a command");
    println!("ROWS_BEGIN\n{out}\nROWS_END");
}

fn script(bin: &Path, name: &str, log: &Path, stdout: &str) {
    let path = bin.join(name);
    fs::write(
        &path,
        format!(
            "#!/bin/sh\necho \"{name} $*\" >> '{}'\necho '{stdout}'\n",
            log.display()
        ),
    )
    .expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("executable");
}

struct Outcome {
    rows: String,
    asked: String,
}

/// Lays out a scratch brew and mise, runs the child with `extra` set, and returns the rows
/// it printed and what the fake installers were asked.
fn run_child(config: Option<&str>, extra: &[(&str, &str)]) -> Outcome {
    run_child_with_mise(config, extra, None)
}

/// As [`run_child`], with `mise_body` as the fake `mise` script's body when given.
fn run_child_with_mise(
    config: Option<&str>,
    extra: &[(&str, &str)],
    mise_body: Option<&str>,
) -> Outcome {
    let scratch = ScratchHome::new().expect("scratch");
    let root = scratch.root().to_path_buf();
    let brew = root.join("brew");
    let cellar = brew.join("Cellar/block-goose-cli/1.2.3");
    fs::create_dir_all(&cellar).expect("cellar");
    fs::write(
        cellar.join("INSTALL_RECEIPT.json"),
        r#"{"source":{"tap":"homebrew/core"}}"#,
    )
    .expect("receipt");
    fs::create_dir_all(brew.join("opt")).expect("opt");
    symlink(
        "../Cellar/block-goose-cli/1.2.3",
        brew.join("opt/block-goose-cli"),
    )
    .expect("opt link");
    let cache = root.join("brew-cache");
    fs::create_dir_all(cache.join("api/internal")).expect("cache dir");
    fs::write(cache.join("api/internal/packages.arm64_tahoe.jws.json"), "").expect("cache");
    let home = root.join("home");
    let codex = home.join(".local/share/mise/installs/codex");
    fs::create_dir_all(codex.join("0.160.0")).expect("mise install");
    fs::write(
        codex.join(".mise.backend.toml"),
        "short = \"codex\"\nfull = \"aqua:openai/codex\"\n",
    )
    .expect("backend file");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let log = root.join("asked.log");
    // The fake brew sits under the prefix whose files are read, as the check requires.
    let brew_bin = brew.join("bin");
    fs::create_dir_all(&brew_bin).expect("brew bin");
    script(
        &brew_bin,
        "brew",
        &log,
        r#"{"formulae":[{"name":"block-goose-cli","current_version":"1.3.0"}]}"#,
    );
    script(&bin, "mise", &log, "0.160.0");
    if let Some(body) = mise_body {
        fs::write(bin.join("mise"), format!("#!/bin/sh\n{body}\n")).expect("script");
    }
    if let Some(text) = config {
        fs::create_dir_all(root.join("state")).expect("state dir");
        fs::write(root.join("state/config.toml"), text).expect("config");
    }

    let mut child = std::process::Command::new(std::env::current_exe().expect("this test binary"));
    child
        .args(["--ignored", "--exact", "child_runs_tools", "--nocapture"])
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            std::env::join_paths([&brew_bin, &bin]).expect("PATH"),
        )
        .env("HOMEBREW_REPOSITORY", &brew)
        .env("HOMEBREW_PREFIX", &brew)
        .env("HOMEBREW_CACHE", &cache)
        .env("USHER_CHECK_CHILD_ROOT", &root);
    for (name, value) in extra {
        child.env(name, value);
    }
    let out = child.output().expect("a child run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("ROWS_END"),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows = stdout
        .split("ROWS_BEGIN\n")
        .nth(1)
        .and_then(|rest| rest.split("\nROWS_END").next())
        .expect("rows between the markers")
        .to_string();
    Outcome {
        rows,
        asked: fs::read_to_string(&log).unwrap_or_default(),
    }
}

#[test]
fn usher_tools_asks_each_installer_and_prints_the_answer() {
    let outcome = run_child(None, &[]);
    assert!(
        outcome
            .rows
            .contains("goose  installed  brew homebrew/core  1.2.3  1.3.0  behind"),
        "{}",
        outcome.rows
    );
    assert!(
        outcome
            .rows
            .contains("codex  installed  mise aqua  0.160.0  0.160.0  current"),
        "{}",
        outcome.rows
    );
    assert_eq!(
        outcome.asked,
        "mise latest codex\nbrew outdated --json=v2\n"
    );
}

#[test]
fn usher_tools_honors_the_environment_switch() {
    let outcome = run_child(None, &[("USHER_BEHIND_CHECK", "off")]);
    assert!(
        outcome.rows.contains("unknown (the version check is off)"),
        "{}",
        outcome.rows
    );
    assert_eq!(outcome.asked, "");
}

#[test]
fn usher_tools_reads_the_switch_from_config_toml_in_the_state_directory() {
    let outcome = run_child(Some("[tools]\nbehind_check = \"off\"\n"), &[]);
    assert!(
        outcome.rows.contains("unknown (the version check is off)"),
        "{}",
        outcome.rows
    );
    assert_eq!(outcome.asked, "");
}

/// The real limit, through `run`: this test takes the ten seconds it pins.
#[test]
fn a_query_that_hangs_reads_unknown_after_ten_seconds_and_the_others_still_answer() {
    let outcome = run_child_with_mise(None, &[], Some("/bin/sleep 15\necho 0.160.0"));
    let codex = outcome
        .rows
        .lines()
        .find(|line| line.starts_with("codex"))
        .expect("a codex row");
    assert!(codex.contains("timed out after 10s"), "{}", outcome.rows);
    assert!(codex.contains("unknown ("), "{}", outcome.rows);
    assert!(!codex.ends_with("error"), "{}", outcome.rows);
    assert!(!codex.ends_with("current"), "{}", outcome.rows);
    assert!(
        outcome.rows.contains("1.2.3  1.3.0  behind"),
        "{}",
        outcome.rows
    );
}
