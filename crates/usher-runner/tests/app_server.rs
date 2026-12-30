//! The app-server exchange: what the child is given and when it is stopped.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};

use usher_core::AppServer;
use usher_runner::ProcessRunner;
use usher_testkit::ScratchHome;

const PLANTED: [&str; 5] = [
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "CODEX_HOME",
    "MARVEL_SOCKET",
];

fn runner(scratch: &ScratchHome, script: &str) -> ProcessRunner {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("codex"), script).expect("stub");
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).expect("mode");
    ProcessRunner::with_parent_environment(
        [
            (
                "PATH".to_string(),
                format!("{}:/usr/bin:/bin", bin.display()),
            ),
            ("HOME".to_string(), "/marker-real-home".to_string()),
            ("XDG_CONFIG_HOME".to_string(), "/marker-xdg".to_string()),
        ]
        .into_iter()
        .chain(
            PLANTED
                .iter()
                .map(|name| ((*name).to_string(), "marker-planted-variable".to_string())),
        )
        .collect(),
    )
}

#[test]
fn the_child_gets_path_and_the_named_pairs_only() {
    let scratch = ScratchHome::new().expect("scratch");
    let seen = scratch.root().join("env");
    let script = format!(
        "#!/bin/sh\nenv > '{}'\nwhile IFS= read -r l; do case \"$l\" in *'\"id\":1'*) echo '{{\"id\":1,\"result\":{{}}}}';; *'\"id\":2'*) echo '{{\"id\":2,\"result\":{{\"ok\":true}}}}';; esac; done\n",
        seen.display()
    );
    let home = scratch.root().join("fixture-home");
    fs::create_dir(&home).expect("home");
    let home = home.display().to_string();
    let answers = runner(&scratch, &script)
        .exchange(
            &[("HOME", &home)],
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(10),
        )
        .expect("an exchange");
    assert_eq!(answers, vec![Ok(serde_json::json!({"ok": true}))]);
    let env = fs::read_to_string(seen).expect("the child's environment");
    assert!(env.contains(&format!("HOME={home}")));
    assert!(!env.contains("marker-"), "{env}");
    let names: Vec<&str> = env.lines().filter_map(|l| l.split('=').next()).collect();
    for name in &names {
        assert!(
            ["PATH", "HOME", "PWD", "SHLVL", "_"].contains(name),
            "the child got {name}"
        );
    }
    assert!(names.contains(&"PATH") && names.contains(&"HOME"));
}

#[test]
fn a_server_that_does_not_answer_is_stopped_at_the_deadline() {
    let scratch = ScratchHome::new().expect("scratch");
    let (own, child) = (scratch.root().join("pid"), scratch.root().join("child"));
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nsleep 30 &\necho $! > '{}'\nwait\n",
        own.display(),
        child.display()
    );
    let server = runner(&scratch, &script);
    let started = Instant::now();
    let refused = server
        .exchange(
            &[],
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(2),
        )
        .expect_err("no answer");
    assert!(refused.contains("in time"), "{refused}");
    assert!(started.elapsed() < Duration::from_secs(10));
    for file in [own, child] {
        let pid: i32 = fs::read_to_string(&file)
            .expect("the stub wrote its pid")
            .trim()
            .parse()
            .expect("a pid");
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err()
        });
        assert!(gone, "process {pid} is still running");
    }
}

/// The exchange against `script`, with `params`, under a deadline and within a limit, in
/// seconds.
fn refused_within(script: &str, params: serde_json::Value, deadline: u64, limit: u64) -> String {
    let scratch = ScratchHome::new().expect("scratch");
    let server = runner(&scratch, script);
    let started = Instant::now();
    let refused = server
        .exchange(
            &[],
            &[("config/read", params)],
            Duration::from_secs(deadline),
        )
        .expect_err("no usable answer");
    assert!(started.elapsed() < Duration::from_secs(limit), "{refused}");
    refused
}

fn refused_in_time(script: &str, params: serde_json::Value) -> String {
    refused_within(script, params, 2, 8)
}

const ANSWER_INIT: &str = "#!/bin/sh\nread -r l\necho '{\"id\":1,\"result\":{}}'\n";

// Finite, so a reader that never checks the time still ends: 4000 lines of 100 KB.
#[test]
fn a_flood_of_other_lines_does_not_pass_the_deadline() {
    let script = format!(
        "{ANSWER_INIT}l=\"[$(head -c 50000 /dev/zero | tr '\\0' 1 | sed 's/1/1,/g')1]\"\nyes \"$l\" | head -n 4000\nsleep 30\n"
    );
    let refused = refused_within(&script, serde_json::json!({}), 5, 8);
    assert!(
        refused.contains("config/read") && refused.contains("in time"),
        "{refused}"
    );
}

#[test]
fn a_line_over_the_limit_is_refused() {
    let script = format!("{ANSWER_INIT}head -c 40000000 /dev/zero | tr '\\0' a\nsleep 30\n");
    let refused = refused_in_time(&script, serde_json::json!({}));
    assert!(refused.contains("too long"), "{refused}");
}

#[test]
fn a_server_that_stops_reading_does_not_block_the_write() {
    let script = format!("{ANSWER_INIT}sleep 30\n");
    refused_in_time(&script, serde_json::json!({"big": "x".repeat(4_000_000)}));
}

// codex repeats a config of up to 1 MiB in its answer more than once.
#[test]
fn an_answer_of_four_megabytes_is_accepted() {
    let scratch = ScratchHome::new().expect("scratch");
    let script = format!(
        "{ANSWER_INIT}read -r l\nread -r l\nprintf '{{\"id\":2,\"result\":\"'\nhead -c 4000000 /dev/zero | tr '\\0' a\necho '\"}}'\nsleep 30\n"
    );
    let answers = runner(&scratch, &script)
        .exchange(
            &[],
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(10),
        )
        .expect("an exchange");
    assert_eq!(
        answers[0].as_ref().map(|v| v.as_str().map(str::len)),
        Ok(Some(4_000_000))
    );
}

#[test]
fn a_home_that_is_missing_is_refused() {
    let scratch = ScratchHome::new().expect("scratch");
    let missing = scratch.root().join("no-home").display().to_string();
    let refused = runner(&scratch, "#!/bin/sh\nsleep 30\n")
        .exchange(
            &[("HOME", &missing)],
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(2),
        )
        .expect_err("no home");
    assert!(refused.contains("HOME"), "{refused}");
}

fn refused_home(homes: &[&str]) -> String {
    let scratch = ScratchHome::new().expect("scratch");
    let env: Vec<(&str, &str)> = homes.iter().map(|home| ("HOME", *home)).collect();
    runner(&scratch, "#!/bin/sh\nsleep 30\n")
        .exchange(
            &env,
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(2),
        )
        .expect_err("refused")
}

#[test]
fn a_home_given_twice_is_refused() {
    let refused = refused_home(&["/", "/"]);
    assert!(refused.contains("more than once"), "{refused}");
}

#[test]
fn a_relative_home_is_refused() {
    let refused = refused_home(&["."]);
    assert!(refused.contains("absolute"), "{refused}");
}
