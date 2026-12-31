//! The time limit on an installer query: a query that passes it is an error naming the
//! command and the limit, and nothing it started is left running. Every program is a stub
//! script in a scratch home, so no installer runs and no network is used. Every sleep
//! ends by itself.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use nix::{sys::signal::kill, unistd::Pid};
use usher_core::Runner;
use usher_runner::{ProcessRunner, QUERY_TIME_LIMIT};
use usher_testkit::ScratchHome;

/// Writing an executable and then forking while another thread holds it open for
/// writing can fail with "Text file busy", so each test holds this for its whole body.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

fn spawn_lock() -> MutexGuard<'static, ()> {
    SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

const BREW: [&str; 3] = ["brew", "outdated", "--json=v2"];
const SHORT: Duration = Duration::from_secs(2);

struct Rig {
    scratch: ScratchHome,
}

impl Rig {
    fn new(brew_body: &str) -> Self {
        let scratch = ScratchHome::new().expect("a scratch home");
        let bin = scratch.root().join("bin");
        fs::create_dir_all(&bin).expect("a stub bin directory");
        let brew = bin.join("brew");
        fs::write(&brew, format!("#!/bin/sh\n{brew_body}\n")).expect("a stub script");
        fs::set_permissions(&brew, fs::Permissions::from_mode(0o755)).expect("an executable");
        Self { scratch }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.scratch.root().join(name)
    }

    fn runner(&self) -> ProcessRunner {
        let path = self.file("bin").to_string_lossy().into_owned();
        ProcessRunner::with_parent_environment(vec![("PATH".to_string(), path)])
    }

    /// The process id a stub wrote to `name`.
    fn pid(&self, name: &str) -> Pid {
        let text = fs::read_to_string(self.file(name)).expect("the stub wrote its pid");
        Pid::from_raw(text.trim().parse().expect("a pid"))
    }
}

/// Whether `pid` stops existing within two seconds.
fn is_gone(pid: Pid) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if kill(pid, None).is_err() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn a_runner_limits_each_query_to_ten_seconds() {
    let runner = ProcessRunner::with_parent_environment(Vec::new());
    assert_eq!(QUERY_TIME_LIMIT, Duration::from_secs(10));
    assert_eq!(runner.time_limit(), QUERY_TIME_LIMIT);
}

#[test]
fn a_query_past_the_limit_is_an_error_naming_the_command_and_the_limit() {
    let _guard = spawn_lock();
    let rig = Rig::new("/bin/sleep 8\necho late");
    let started = Instant::now();
    let err = rig
        .runner()
        .with_time_limit(SHORT)
        .run(&BREW, &[])
        .expect_err("a query past the limit has no answer");
    assert!(err.contains("brew outdated --json=v2"), "{err}");
    assert!(err.contains("timed out after 2s"), "{err}");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "it waited: {err}"
    );
}

#[test]
fn a_timed_out_query_and_the_child_it_started_are_both_stopped() {
    let _guard = spawn_lock();
    let rig = Rig::new("");
    let (own, child) = (rig.file("own.pid"), rig.file("child.pid"));
    let body = format!(
        "#!/bin/sh\necho $$ > '{}'\n/bin/sleep 8 &\necho $! > '{}'\nwait\n",
        own.display(),
        child.display()
    );
    fs::write(rig.file("bin/brew"), body).expect("a stub script");
    let started = Instant::now();
    rig.runner()
        .with_time_limit(SHORT)
        .run(&BREW, &[])
        .expect_err("a query past the limit has no answer");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "it waited for the sleep to end"
    );
    assert!(is_gone(rig.pid("own.pid")), "the query is still running");
    assert!(is_gone(rig.pid("child.pid")), "its child is still running");
}

#[test]
fn a_child_that_holds_the_output_open_after_the_query_ends_is_timed_out_and_stopped() {
    let _guard = spawn_lock();
    let rig = Rig::new("");
    let child = rig.file("child.pid");
    let body = format!(
        "#!/bin/sh\n/bin/sleep 8 &\necho $! > '{}'\necho 1.0.0\n",
        child.display()
    );
    fs::write(rig.file("bin/brew"), body).expect("a stub script");
    let started = Instant::now();
    let err = rig
        .runner()
        .with_time_limit(SHORT)
        .run(&BREW, &[])
        .expect_err("output that never closed is not an answer");
    assert!(err.contains("timed out after 2s"), "{err}");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "it waited for the sleep to end"
    );
    assert!(is_gone(rig.pid("child.pid")), "its child is still running");
}

#[test]
fn a_query_runs_in_the_root_directory_whatever_the_callers_is() {
    let _guard = spawn_lock();
    let rig = Rig::new("pwd");
    let out = rig.runner().run(&BREW, &[]).expect("an answer");
    assert_eq!(out.stdout, "/\n");
}

#[test]
fn a_child_left_behind_by_a_query_that_ended_well_is_stopped() {
    let _guard = spawn_lock();
    let rig = Rig::new("");
    let child = rig.file("child.pid");
    let body = format!(
        "#!/bin/sh\n/bin/sleep 8 >/dev/null 2>&1 &\necho $! > '{}'\necho 1.0.0\n",
        child.display()
    );
    fs::write(rig.file("bin/brew"), body).expect("a stub script");
    let out = rig.runner().run(&BREW, &[]).expect("an answer");
    assert_eq!((out.status, out.stdout.as_str()), (0, "1.0.0\n"));
    assert!(is_gone(rig.pid("child.pid")), "its child is still running");
}

#[test]
fn output_over_the_bound_is_an_error() {
    let _guard = spawn_lock();
    let rig = Rig::new("/usr/bin/head -c 17000000 /dev/zero");
    let answer = rig.runner().run(&BREW, &[]);
    let err = answer
        .map(|out| out.stdout.len())
        .expect_err("output over the bound is not an answer");
    assert!(err.contains("printed more than"), "{err}");
}
