//! An interrupt of usher while a child runs: the child's group is killed and usher ends as
//! the signal would have ended it. The interrupted usher is this test binary run again as
//! a child, so the signal reaches no other test. Every program is a stub script in a
//! scratch home, and every sleep ends by itself.

// The interrupted usher has to be a process of its own, and this is the runner's crate.
#![allow(clippy::disallowed_types)]

use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use usher_core::{AppServer, Runner};
use usher_runner::ProcessRunner;
use usher_testkit::ScratchHome;

const BREW: [&str; 3] = ["brew", "outdated", "--json=v2"];

fn stub(root: &Path, name: &str, body: &str) {
    let path = root.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a stub script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("an executable");
}

fn runner(root: &Path) -> ProcessRunner {
    let path = root.to_string_lossy().into_owned();
    ProcessRunner::with_parent_environment(vec![("PATH".to_string(), path)])
}

fn until<T>(what: impl Fn() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if let Some(found) = what() {
            return Some(found);
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
#[ignore = "run by the tests below as the usher that is interrupted"]
fn child_with_a_stuck_query() {
    let Some(root) = std::env::var_os("USHER_SIGNAL_ROOT") else {
        return;
    };
    let root = Path::new(&root);
    let _ = runner(root).run(&BREW, &[]);
}

#[test]
#[ignore = "run by the tests below as the usher that is interrupted"]
fn child_with_a_stuck_app_server() {
    let Some(root) = std::env::var_os("USHER_SIGNAL_ROOT") else {
        return;
    };
    let root = Path::new(&root);
    let _ = runner(root).exchange(&[], &[], Duration::from_secs(8));
}

/// Runs `child`, waits for the program `name` to start, sends `signal` to the child
/// and checks both ends.
/// It needs these signals not ignored in the shell that runs it.
fn interrupt(child: &str, name: &str, signal: Signal) {
    let scratch = ScratchHome::new().expect("a scratch home");
    let root = scratch.root();
    let pid_file = root.join("own.pid");
    // Written whole, then renamed, so the pid is never read half written.
    stub(
        root,
        name,
        &format!(
            "echo $$ > '{0}.tmp'\n/bin/mv '{0}.tmp' '{0}'\nexec /bin/sleep 8",
            pid_file.display()
        ),
    );
    let mut usher = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--ignored", "--exact", child])
        .env("USHER_SIGNAL_ROOT", root)
        .stdout(Stdio::null())
        .spawn()
        .expect("a child run");
    let started = until(|| fs::read_to_string(&pid_file).ok()).expect("the program started");
    let started = Pid::from_raw(started.trim().parse().expect("a pid"));
    let id = i32::try_from(usher.id()).expect("a pid");
    kill(Pid::from_raw(id), signal).expect("the interrupt is sent");
    let status = usher.wait().expect("the child ends");
    let gone = until(|| kill(started, None).is_err().then_some(()));
    assert!(gone.is_some(), "the program outlived the interrupted usher");
    assert_eq!(status.signal(), Some(signal as i32), "{status:?}");
}

#[test]
fn an_interrupt_during_a_query_stops_it_and_ends_usher_by_the_signal() {
    interrupt("child_with_a_stuck_query", "brew", Signal::SIGINT);
}

#[test]
fn an_interrupt_during_an_app_server_exchange_stops_it_and_ends_usher_by_the_signal() {
    interrupt("child_with_a_stuck_app_server", "codex", Signal::SIGINT);
}

#[test]
fn a_termination_during_a_query_stops_it_and_ends_usher_by_the_signal() {
    interrupt("child_with_a_stuck_query", "brew", Signal::SIGTERM);
}

#[test]
fn a_hangup_during_a_query_stops_it_and_ends_usher_by_the_signal() {
    interrupt("child_with_a_stuck_query", "brew", Signal::SIGHUP);
}

#[test]
#[ignore = "run by the tests below as a usher started with a signal ignored"]
fn child_with_a_slow_query() {
    let Some(root) = std::env::var_os("USHER_SIGNAL_ROOT") else {
        return;
    };
    let root = Path::new(&root);
    let out = runner(root).run(&BREW, &[]).map(|out| out.stdout);
    assert_eq!(out, Ok("done\n".to_string()));
}

/// Starts a usher with `signal` ignored, sends it that signal during a query, and checks
/// that the query finishes and usher ends normally.
fn stays_ignored(trap: &str, signal: Signal) {
    let scratch = ScratchHome::new().expect("a scratch home");
    let root = scratch.root();
    let pid_file = root.join("own.pid");
    stub(
        root,
        "brew",
        &format!(
            "echo $$ > '{0}.tmp'\n/bin/mv '{0}.tmp' '{0}'\n/bin/sleep 1\necho done",
            pid_file.display()
        ),
    );
    let mut usher = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("trap '' {trap}; exec \"$0\" \"$@\""))
        .arg(std::env::current_exe().expect("this test binary"))
        .args(["--ignored", "--exact", "child_with_a_slow_query"])
        .env("USHER_SIGNAL_ROOT", root)
        .stdout(Stdio::null())
        .spawn()
        .expect("a child run");
    until(|| fs::read_to_string(&pid_file).ok()).expect("the program started");
    let id = i32::try_from(usher.id()).expect("a pid");
    kill(Pid::from_raw(id), signal).expect("the signal is sent");
    let status = usher.wait().expect("the child ends");
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_hangup_ignored_at_start_stays_ignored() {
    stays_ignored("HUP", Signal::SIGHUP);
}

#[test]
fn a_termination_ignored_at_start_stays_ignored() {
    stays_ignored("TERM", Signal::SIGTERM);
}

#[test]
fn an_interrupt_ignored_at_start_stays_ignored() {
    stays_ignored("INT", Signal::SIGINT);
}

#[test]
#[ignore = "run by the test below as a usher signalled after its query"]
fn child_idle_after_a_query() {
    let Some(root) = std::env::var_os("USHER_SIGNAL_ROOT") else {
        return;
    };
    let root = Path::new(&root);
    runner(root).run(&BREW, &[]).expect("an answer");
    fs::write(root.join("answered"), "").expect("the mark");
    thread::sleep(Duration::from_secs(5));
}

/// The signal probe must not leave a handler that takes this signal's default away.
#[test]
fn after_a_query_sigusr2_still_ends_usher() {
    let scratch = ScratchHome::new().expect("a scratch home");
    let root = scratch.root();
    stub(root, "brew", "echo done");
    let mut usher = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--ignored", "--exact", "child_idle_after_a_query"])
        .env("USHER_SIGNAL_ROOT", root)
        .stdout(Stdio::null())
        .spawn()
        .expect("a child run");
    until(|| root.join("answered").exists().then_some(())).expect("the query ran");
    let id = i32::try_from(usher.id()).expect("a pid");
    kill(Pid::from_raw(id), Signal::SIGUSR2).expect("the signal is sent");
    let status = usher.wait().expect("the child ends");
    assert_eq!(status.signal(), Some(Signal::SIGUSR2 as i32), "{status:?}");
}

/// Guards against blocking signals in usher, which a child would inherit.
#[test]
fn a_query_starts_with_no_signal_blocked() {
    let scratch = ScratchHome::new().expect("a scratch home");
    stub(scratch.root(), "brew", "kill -TERM $$\necho survived");
    let err = runner(scratch.root())
        .run(&BREW, &[])
        .map(|out| out.stdout)
        .expect_err("the query ends by its own signal");
    assert!(err.contains("without an exit status"), "{err}");
}
