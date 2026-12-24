//! The one real [`Runner`] (AD-15, option A of the runner placement ruling): the only
//! crate that starts a process.
//!
//! It refuses any command outside the allowed invocations before it spawns, starts the
//! child without a shell, and hands the child a cleared environment plus a named
//! allowlist and the pairs the caller passes.

#![forbid(unsafe_code)]
// This crate is the one place that may name `std::process::Command`: the workspace
// clippy.toml refuses that type everywhere else. The named exceptions (a probe child in
// usher-probes and the test support in usher-testkit) carry their own allows.
#![allow(
    clippy::disallowed_types,
    reason = "usher-runner is the one production spawner"
)]

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use serde_json::{Value, json};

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
pub const APP_SERVER_ARGV: [&str; 2] = ["codex", "app-server"];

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

/// Runs allowed commands as child processes.
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    parent: Vec<(String, String)>,
}

impl ProcessRunner {
    /// A runner that copies the allowlisted names out of `parent`, the environment the
    /// caller names as inherited.
    pub fn with_parent_environment(parent: Vec<(String, String)>) -> Self {
        Self { parent }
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
        let output = command
            .output()
            .map_err(|e| format!("the command `{text}` could not start: {e}"))?;
        let status = output
            .status
            .code()
            .ok_or_else(|| format!("the command `{text}` ended without an exit status"))?;
        Ok(RunOutput {
            status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        })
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
        // Its own group, so whatever it starts is stopped with it.
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|e| format!("the app server could not start: {}", e.kind()))?;
        let answers = converse(&mut child, requests, Instant::now() + deadline);
        if let Ok(group) = i32::try_from(child.id()) {
            // Fails only when the whole group has already exited.
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
        let _ = child.wait();
        answers
    }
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
    let (send, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut ask = |id: usize, method: &str, params: &Value| {
        let mut message = json!({"id": id, "method": method});
        if !params.is_null() {
            message["params"] = params.clone();
        }
        writeln!(input, "{message}").map_err(|_| "the app server closed its input".to_string())?;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = lines
                .recv_timeout(left)
                .map_err(|_| format!("the app server did not answer {method} in time"))?;
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if reply.get("id").and_then(Value::as_u64) != Some(id as u64) {
                continue;
            }
            if id == 1 {
                // The notification that ends the handshake. A closed pipe shows on the next ask.
                let _ = writeln!(input, "{}", json!({"method": "initialized"}));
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
