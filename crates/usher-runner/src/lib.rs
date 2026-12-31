//! The one real [`Runner`] (AD-15, option A of the runner placement ruling): the only
//! crate that starts a process.
//!
//! It refuses any command outside the allowed invocations before it spawns, starts the
//! child without a shell, and hands the child a cleared environment plus a named
//! allowlist and the pairs the caller passes.
//!
//! Each command runs in its own process group under a time limit. Past the limit the
//! group is killed. Because the group is not the terminal's, an interrupt typed at usher
//! does not reach a running command, and a descendant that leaves the group is not
//! stopped.
//!
//! From the first command on, those of SIGINT, SIGTERM and SIGHUP that were not ignored
//! are caught: the groups of the children then running are killed and the process ends as
//! the signal would have ended it. An ignored one stays ignored. SIGKILL cannot be caught.

#![forbid(unsafe_code)]
// This crate is the one place that may name `std::process::Command`: the workspace
// clippy.toml refuses that type everywhere else. The named exceptions (a probe child in
// usher-probes and the test support in usher-testkit) carry their own allows.
#![allow(
    clippy::disallowed_types,
    reason = "usher-runner is the one production spawner"
)]

mod ignored;

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use nix::{
    sys::signal::{Signal, killpg},
    unistd::{Pid, getpgrp},
};
use rustix::{
    io::Errno,
    process::{WaitId, WaitIdOptions, waitid},
};
use serde_json::{Value, json};
use signal_hook::{iterator::Signals, low_level::emulate_default_handler};

use usher_core::{AppServer, RunOutput, Runner, allowed_invocations};

/// The names copied from the inherited environment into a child. Nothing else is.
///
/// Each name is here for a stated reason, and none is a credential:
/// - `HOME`: brew and mise read their per-user configuration and caches under it.
/// - `PATH`: the child finds its own tools (brew calls curl and git, mise calls its
///   plugins) and the runner finds `brew` and `mise` on it.
/// - `TMPDIR`: both tools write scratch files, and a scratch home redirects them.
/// - `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`: mise reads its cache,
///   configuration and data from these when they are set.
/// - `XDG_STATE_HOME`: the `tools` verb falls back to it for mise's state directory
///   (`usher-core/src/tools.rs`, the `mise_state` lookup).
/// - `HOMEBREW_REPOSITORY`, `HOMEBREW_PREFIX`: the `tools` verb finds brew from them
///   (`tools.rs`, `brew_paths`), so the child must find the same brew.
/// - `HOMEBREW_CACHE`: the brew cache directory the check reads (`tools.rs`, `brew_paths`).
/// - `MISE_DATA_DIR`, `MISE_CACHE_DIR`, `MISE_STATE_DIR`: mise's data, cache and state
///   directories the check reads (`tools.rs`, `mise_data`, `mise_cache`, `mise_state`).
///
/// These are the installer variables the `tools` verb reads (`INSTALLER_VARIABLES` in
/// `usher-cli/src/lib.rs`), so the child looks where the check looks.
pub const ENV_ALLOWLIST: &[&str] = &[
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
    "MISE_STATE_DIR",
];

/// The one app server usher starts, only through [`AppServer`] and against a reduced copy.
pub const APP_SERVER_ARGV: [&str; 4] = ["codex", "app-server", "-c", "features.plugins=false"];

/// Programs whose allowed invocation is the table entry and nothing more.
const EXACT_PROGRAMS: &[&str] = &["brew"];

/// Programs whose allowed invocation is the table entry as a fixed prefix plus exactly one
/// more argument, which is a name and never an option.
const PREFIX_PLUS_ONE_PROGRAMS: &[&str] = &["mise"];

/// Whether `argv` is one of the commands usher may run: a brew entry matches exactly, and
/// a mise entry matches as its fixed prefix plus one argument that is not empty and does
/// not start with `-`.
pub fn is_allowed(argv: &[&str]) -> bool {
    let Some(program) = argv.first() else {
        return false;
    };
    allowed_invocations().iter().any(|entry| {
        if entry.first() != Some(program) {
            false
        } else if EXACT_PROGRAMS.contains(program) {
            argv == *entry
        } else if PREFIX_PLUS_ONE_PROGRAMS.contains(program) {
            argv.len() == entry.len() + 1
                && argv.starts_with(entry)
                && argv.last().is_some_and(|name| is_name(name))
        } else {
            false
        }
    })
}

/// A name the runner may pass as the one argument: not empty, and not an option.
fn is_name(argument: &str) -> bool {
    !argument.is_empty() && !argument.starts_with('-')
}

/// How long one installer query may take (director's ruling under story 2.1). A chosen
/// value, not a measured one. It is not a setting.
pub const QUERY_TIME_LIMIT: Duration = Duration::from_secs(10);

/// Runs allowed commands as child processes.
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    parent: Vec<(String, String)>,
    limit: Duration,
}

impl ProcessRunner {
    /// A runner that copies the allowlisted names out of `parent`, the environment the
    /// caller names as inherited.
    pub fn with_parent_environment(parent: Vec<(String, String)>) -> Self {
        Self {
            parent,
            limit: QUERY_TIME_LIMIT,
        }
    }

    /// The same runner with a different limit, so a test need not wait for the real one.
    pub fn with_time_limit(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    /// How long one query of this runner may take.
    pub fn time_limit(&self) -> Duration {
        self.limit
    }

    /// A runner whose inherited environment is this process's own. Only the allowlisted
    /// names are read, and a value that is not UTF-8 is left out.
    pub fn from_process_environment() -> Self {
        let parent = ENV_ALLOWLIST
            .iter()
            .filter_map(|name| {
                std::env::var(name)
                    .ok()
                    .map(|value| ((*name).to_string(), value))
            })
            .collect();
        Self::with_parent_environment(parent)
    }
}

impl Runner for ProcessRunner {
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String> {
        let text = argv.join(" ");
        if !is_allowed(argv) {
            return Err(format!("the command `{text}` is not allowed to run"));
        }
        let mut command = Command::new(argv[0]);
        command.args(&argv[1..]);
        command.env_clear();
        for name in ENV_ALLOWLIST {
            if let Some((_, value)) = self.parent.iter().find(|(n, _)| n == name) {
                command.env(name, value);
            }
        }
        // A query pair is set after the inherited names, so it wins over one of the same name.
        for (name, value) in env {
            command.env(name, value);
        }
        command.stdin(Stdio::null());
        command.stderr(Stdio::null());
        command.stdout(Stdio::piped());
        // One fixed directory, so a project file in the caller's cannot change an answer.
        command.current_dir("/");
        // A group of its own, led by the child, so a timeout can stop what it started.
        command.process_group(0);
        let mut group = Group::start(&mut command)
            .map_err(|e| format!("the command `{text}` could not start: {e}"))?;
        let Some(pipe) = group.child().and_then(|child| child.stdout.take()) else {
            return Err(format!("the command `{text}` gave no standard output"));
        };
        let (status, stdout) =
            finish(group, pipe, self.limit).map_err(|why| format!("the command `{text}` {why}"))?;
        let status = status
            .code()
            .ok_or_else(|| format!("the command `{text}` ended without an exit status"))?;
        Ok(RunOutput {
            status,
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
        })
    }
}

/// Reads the child's standard output to its end, up to [`OUTPUT_LIMIT`], and waits for it
/// to exit, both within `limit`. Otherwise the reason is returned, and dropping `group`
/// stops the child.
///
/// The exit is seen without reaping, so every signal to the group is sent while the group
/// id is still the child's own. Once it has exited, what it left in its group is killed.
fn finish(
    mut group: Group,
    mut pipe: ChildStdout,
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>), String> {
    let deadline = Instant::now() + limit;
    let (sender, receiver) = mpsc::channel();
    // Not joined: a descendant that left the group could hold the pipe open for good.
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = (&mut pipe)
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        // The receiver is gone when the query has already timed out.
        let _ = sender.send(read);
    });
    let timed_out = || format!("timed out after {limit:?}");
    let stdout = match receiver.recv_timeout(limit) {
        Ok(Ok(bytes)) if bytes.len() as u64 > OUTPUT_LIMIT => {
            return Err(format!("printed more than {OUTPUT_LIMIT} bytes"));
        }
        Ok(Ok(bytes)) => bytes,
        Ok(Err(err)) => return Err(format!("output could not be read: {err}")),
        Err(_) => return Err(timed_out()),
    };
    let gone = || "could not be waited for: it is no longer running".to_string();
    let child = group.child().ok_or_else(gone)?;
    let id = WaitId::Pid(rustix::process::Pid::from_child(child));
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
    loop {
        match waitid(id.clone(), peek) {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => return Err(timed_out()),
            Err(Errno::INTR) => {}
            Err(err) => {
                // With no such child there is nothing that may be signalled.
                if err == Errno::CHILD {
                    group.forget();
                }
                return Err(format!("could not be waited for: {err}"));
            }
        }
    }
    match group.end() {
        Ok(status) => Ok((status, stdout)),
        Err(err) => Err(format!("could not be waited for: {err}")),
    }
}

/// The leader ids of the children now running. The lock is held over a spawn and its
/// record, and over a kill and its removal, which comes before the reap, so a listed
/// group's leader is never reaped.
static GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn groups() -> MutexGuard<'static, Vec<u32>> {
    GROUPS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts, once, the thread that takes the signals. It registers them itself, so none is
/// caught with no thread to act on it.
fn watch_signals() -> io::Result<()> {
    static WATCH: OnceLock<Result<(), String>> = OnceLock::new();
    WATCH
        .get_or_init(|| {
            let wanted = ignored::not_ignored().map_err(|err| err.to_string())?;
            if wanted.is_empty() {
                return Ok(());
            }
            let (ready, registered) = mpsc::channel();
            thread::Builder::new()
                .spawn(move || {
                    let mut signals = match Signals::new(wanted) {
                        Ok(signals) => signals,
                        Err(err) => {
                            let _ = ready.send(Err(err.to_string()));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(()));
                    for signal in signals.forever() {
                        // Held to the end, so nothing is spawned or reaped from here on.
                        let groups = groups();
                        for &id in groups.iter() {
                            kill_group(id);
                        }
                        let _ = emulate_default_handler(signal);
                    }
                })
                .map_err(|err| err.to_string())?;
            registered.recv().map_err(|err| err.to_string())?
        })
        .clone()
        .map_err(|err| io::Error::other(format!("signals could not be caught: {err}")))
}

/// Kills the process group led by `id`. It must be called only while that leader is not
/// yet reaped.
fn kill_group(id: u32) {
    // 0 and 1 and usher's own group are never signalled.
    if let Ok(id) = i32::try_from(id) {
        let group = Pid::from_raw(id);
        if id > 1 && group != getpgrp() {
            // An error means nothing in the group is left to signal.
            let _ = killpg(group, Signal::SIGKILL);
        }
    }
}

/// A child that leads its own process group, listed in [`GROUPS`] until it is reaped.
/// Dropping it, on a panic too, kills the group and reaps the child.
struct Group(Option<Child>);

impl Group {
    fn start(command: &mut Command) -> io::Result<Self> {
        watch_signals()?;
        let mut groups = groups();
        let child = command.spawn()?;
        groups.push(child.id());
        drop(groups);
        Ok(Self(Some(child)))
    }

    fn child(&mut self) -> Option<&mut Child> {
        self.0.as_mut()
    }

    /// Kills the group and then reaps the child.
    fn end(&mut self) -> io::Result<ExitStatus> {
        let Some(mut child) = self.0.take() else {
            return Err(io::Error::other("the child is already reaped"));
        };
        let mut groups = groups();
        kill_group(child.id());
        let _ = child.kill();
        groups.retain(|&id| id != child.id());
        // Unlisted, so the signal thread no longer needs to be held off.
        drop(groups);
        child.wait()
    }

    /// Unlists a child that is not ours to signal.
    fn forget(&mut self) {
        let mut groups = groups();
        if let Some(child) = self.0.take() {
            groups.retain(|&id| id != child.id());
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

impl AppServer for ProcessRunner {
    fn exchange(
        &self,
        env: &[(&str, &str)],
        requests: &[(&str, Value)],
        deadline: Duration,
    ) -> Result<Vec<Result<Value, String>>, String> {
        let mut command = Command::new(APP_SERVER_ARGV[0]);
        command.args(&APP_SERVER_ARGV[1..]);
        command.env_clear();
        // Of the inherited environment the server gets `PATH` and nothing else.
        if let Some((_, path)) = self.parent.iter().find(|(n, _)| n == "PATH") {
            command.env("PATH", path);
        }
        command.envs(env.iter().copied());
        command.stdin(Stdio::piped());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::null());
        // The server reads config from its working directory, so it never gets the
        // caller's: the HOME it is given, or the root directory when it is given none.
        let mut homes = env.iter().filter(|(n, _)| *n == "HOME");
        match (homes.next(), homes.next()) {
            (_, Some(_)) => {
                return Err("the app server's HOME is given more than once".to_string());
            }
            (Some((_, home)), None) if !Path::new(home).is_absolute() => {
                return Err("the app server's HOME is not an absolute path".to_string());
            }
            (Some((_, home)), None) if !Path::new(home).is_dir() => {
                return Err("the app server's HOME directory is missing".to_string());
            }
            (Some((_, home)), None) => command.current_dir(home),
            (None, _) => command.current_dir("/"),
        };
        // Its own group, stopped as a group. A helper that makes a group of its own,
        // as codex's git helper does, is not reached by this.
        command.process_group(0);
        let mut group = Group::start(&mut command)
            .map_err(|e| format!("the app server could not start: {}", e.kind()))?;
        let child = group.child().ok_or("the app server is not running")?;
        converse(child, requests, Instant::now() + deadline)
    }
}

/// The longest answer line taken, and how many lines wait to be looked at. Together they
/// bound what a server can make usher hold.
const LINE_LIMIT: u64 = 16 * 1024 * 1024;
const QUEUE: usize = 4;
/// The most a query may print.
const OUTPUT_LIMIT: u64 = LINE_LIMIT;

/// The server's lines, read on a thread of their own. `None` is a line over the limit.
fn read_lines(output: impl Read + Send + 'static) -> mpsc::Receiver<Option<String>> {
    let (send, lines) = mpsc::sync_channel(QUEUE);
    thread::spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = Vec::new();
            match (&mut output)
                .take(LINE_LIMIT + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) | Err(_) => break,
                Ok(_) if line.len() as u64 > LINE_LIMIT => {
                    let _ = send.send(None);
                    break;
                }
                Ok(_) => {
                    let line = String::from_utf8_lossy(&line).into_owned();
                    if send.send(Some(line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
    lines
}

/// The handshake and then each request in turn, one JSON object per line. An error reply
/// gives its code only; the server's message can quote the files it read.
fn converse(
    child: &mut Child,
    requests: &[(&str, Value)],
    end: Instant,
) -> Result<Vec<Result<Value, String>>, String> {
    let mut input = child.stdin.take().ok_or("the app server has no input")?;
    let output = child.stdout.take().ok_or("the app server has no output")?;
    let lines = read_lines(output);
    // Writes go through a thread too, so a server that stops reading cannot hold usher
    // past the deadline. The thread ends when the server does.
    let (write, writes) = mpsc::channel::<String>();
    thread::spawn(move || {
        for message in writes {
            if writeln!(input, "{message}").is_err() {
                break;
            }
        }
    });
    let ask = |id: usize, method: &str, params: &Value| {
        let mut message = json!({"id": id, "method": method});
        if !params.is_null() {
            message["params"] = params.clone();
        }
        let closed = |_| "the app server closed its input".to_string();
        write.send(message.to_string()).map_err(closed)?;
        let late = || format!("the app server did not answer {method} in time");
        loop {
            // Checked on every pass: a server that keeps sending other lines never
            // makes the wait itself time out.
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(late());
            }
            let line = match lines.recv_timeout(left) {
                Ok(Some(line)) => line,
                Ok(None) => return Err(format!("the app server's answer to {method} is too long")),
                Err(RecvTimeoutError::Timeout) => return Err(late()),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("the app server closed before it answered {method}"));
                }
            };
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if reply.get("id").and_then(Value::as_u64) != Some(id as u64) {
                continue;
            }
            if id == 1 {
                // The notification that ends the handshake. A closed pipe shows on the next ask.
                let _ = write.send(json!({"method": "initialized"}).to_string());
            }
            if let Some(result) = reply.get("result") {
                return Ok::<_, String>(Ok(result.clone()));
            }
            let code = reply["error"]["code"].as_i64().unwrap_or_default();
            return Ok(Err(format!("error code {code}")));
        }
    };
    let client = json!({"clientInfo": {"name": "usher", "version": env!("CARGO_PKG_VERSION")}});
    ask(1, "initialize", &client)?.map_err(|e| format!("initialize failed with {e}"))?;
    let mut answers = Vec::new();
    for (index, (method, params)) in requests.iter().enumerate() {
        answers.push(ask(index + 2, method, params)?);
    }
    Ok(answers)
}

#[cfg(test)]
mod guard_tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    #[test]
    fn a_panic_still_kills_the_child() {
        let mut command = Command::new("/bin/sleep");
        command.arg("30").process_group(0);
        let child = command.spawn().expect("sleep");
        let pid = Pid::from_raw(i32::try_from(child.id()).expect("a pid"));
        let panicked = std::panic::catch_unwind(move || {
            let _group = Group(Some(child));
            panic!("in the exchange");
        });
        assert!(panicked.is_err());
        assert!(
            nix::sys::signal::kill(pid, None).is_err(),
            "the child is gone"
        );
    }

    /// Hands out one line per read, and counts the reads.
    struct Lines(Arc<AtomicUsize>);

    impl Read for Lines {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            if self.0.fetch_add(1, Ordering::SeqCst) >= 100 {
                return Ok(0);
            }
            into[..2].copy_from_slice(b"x\n");
            Ok(2)
        }
    }

    #[test]
    fn no_more_than_the_queue_waits() {
        let reads = Arc::new(AtomicUsize::new(0));
        let lines = read_lines(Lines(Arc::clone(&reads)));
        thread::sleep(Duration::from_millis(200));
        // The queue is full and the reader holds one more line.
        assert!(reads.load(Ordering::SeqCst) <= QUEUE + 1);
        assert_eq!(lines.iter().count(), 100);
    }
}
