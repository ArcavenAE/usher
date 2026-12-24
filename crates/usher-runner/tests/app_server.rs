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

fn runner(scratch: &ScratchHome, script: &str) -> ProcessRunner {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("codex"), script).expect("stub");
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).expect("mode");
    ProcessRunner::with_parent_environment(vec![
        (
            "PATH".to_string(),
            format!("{}:/usr/bin:/bin", bin.display()),
        ),
        ("HOME".to_string(), "/marker-real-home".to_string()),
        ("XDG_CONFIG_HOME".to_string(), "/marker-xdg".to_string()),
    ])
}

#[test]
fn the_child_gets_path_and_the_named_pairs_only() {
    let scratch = ScratchHome::new().expect("scratch");
    let seen = scratch.root().join("env");
    let script = format!(
        "#!/bin/sh\nenv > '{}'\nwhile IFS= read -r l; do case \"$l\" in *'\"id\":1'*) echo '{{\"id\":1,\"result\":{{}}}}';; *'\"id\":2'*) echo '{{\"id\":2,\"result\":{{\"ok\":true}}}}';; esac; done\n",
        seen.display()
    );
    let answers = runner(&scratch, &script)
        .exchange(
            &[("HOME", "/tmp/fixture-home")],
            &[("config/read", serde_json::json!({}))],
            Duration::from_secs(10),
        )
        .expect("an exchange");
    assert_eq!(answers, vec![Ok(serde_json::json!({"ok": true}))]);
    let env = fs::read_to_string(seen).expect("the child's environment");
    assert!(env.contains("HOME=/tmp/fixture-home"));
    assert!(!env.contains("marker-"), "{env}");
}

#[test]
fn a_server_that_does_not_answer_is_stopped_at_the_deadline() {
    let scratch = ScratchHome::new().expect("scratch");
    let server = runner(&scratch, "#!/bin/sh\nsleep 30\n");
    let started = Instant::now();
    let refused = server
        .exchange(
            &[],
            &[("config/read", serde_json::json!({}))],
            Duration::from_millis(500),
        )
        .expect_err("no answer");
    assert!(refused.contains("in time"), "{refused}");
    assert!(started.elapsed() < Duration::from_secs(10));
}
