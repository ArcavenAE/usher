//! The probe runner: find the harness, check the control, then the claim.

use std::{
    cell::Cell,
    ffi::OsStr,
    fmt, io,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network, Outcome, bare_version},
    network::{denied_argv, host_state},
};

/// How long a started process may run when a spec says nothing.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// How often a running process is checked against its deadline.
const POLL: Duration = Duration::from_millis(10);

/// Why a claim could not be measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmeasured {
    /// The claim needs credentials the probe must not have.
    NeedsCredentials,
    /// The claim needs a network the probe runs without.
    NeedsNetwork,
    /// The run broke; the text says how.
    Broken(String),
}

/// A probe that could not run. It is never a pass and never a refutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRun {
    kind: Unmeasured,
    text: String,
}

/// Which harness a probe is about, so the launcher can give it its own home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    /// Claude Code: it reads the scratch `HOME`.
    ClaudeCode,
    /// codex: it reads `CODEX_HOME`.
    Codex,
    /// goose: it reads the scratch `HOME`.
    Goose,
}

/// What a probe is about and where its harness is looked for.
#[derive(Debug, Clone, Copy)]
pub struct Spec<'a> {
    /// The probe's name.
    pub name: &'a str,
    /// The harness binary name.
    pub binary: &'a str,
    /// Where to look for it; `PATH` when `None`.
    pub search_path: Option<&'a OsStr>,
    /// The localhost ports a run may reach; none by default.
    pub localhost_ports: &'a [u16],
    /// How long a started process may run before it is killed.
    pub timeout: Duration,
    /// Which harness the probe is about.
    pub harness: HarnessKind,
    /// The directory every started process runs in; the caller's own when `None`.
    pub working_dir: Option<&'a Path>,
}

/// The harness a probe runs against.
#[derive(Debug)]
pub struct Harness {
    /// Where the binary was found.
    pub path: PathBuf,
    /// Its bare version number.
    pub version: String,
}

/// The only way a probe starts a process.
#[derive(Debug)]
pub struct Launcher<'a> {
    scratch: &'a ScratchHome,
    host: Network,
    ports: &'a [u16],
    timeout: Duration,
    harness: HarnessKind,
    working_dir: Option<&'a Path>,
    starts: Cell<usize>,
    timed_out: Cell<bool>,
}

impl<'a> Spec<'a> {
    /// A spec with no search path, no localhost ports and the default timeout.
    pub fn new(name: &'a str, binary: &'a str) -> Spec<'a> {
        Spec {
            name,
            binary,
            search_path: None,
            localhost_ports: &[],
            timeout: DEFAULT_TIMEOUT,
            harness: HarnessKind::ClaudeCode,
            working_dir: None,
        }
    }

    /// Names the harness the probe is about.
    pub fn harness(mut self, harness: HarnessKind) -> Spec<'a> {
        self.harness = harness;
        self
    }

    /// Looks for the binary on `path` instead of `PATH`.
    pub fn search_path(mut self, path: &'a OsStr) -> Spec<'a> {
        self.search_path = Some(path);
        self
    }

    /// Allows the run to reach exactly these localhost ports.
    pub fn localhost_ports(mut self, ports: &'a [u16]) -> Spec<'a> {
        self.localhost_ports = ports;
        self
    }

    /// Runs every started process in `dir`, which must exist when it starts.
    pub fn working_dir(mut self, dir: &'a Path) -> Spec<'a> {
        self.working_dir = Some(dir);
        self
    }

    /// Kills a started process that outlives `timeout`.
    pub fn timeout(mut self, timeout: Duration) -> Spec<'a> {
        self.timeout = timeout;
        self
    }
}

impl Launcher<'_> {
    /// Starts `program` with `args` and returns its output. This is the one
    /// place the crate starts a process. The start runs under the network
    /// profile where the host can deny, with an environment of exactly `HOME`,
    /// `PATH`, `TMPDIR` and `LANG` (and `CODEX_HOME` for codex), and is killed
    /// when it outlives the spec's timeout.
    pub fn run(&self, program: impl AsRef<OsStr>, args: &[&str]) -> io::Result<Output> {
        self.starts.set(self.starts.get() + 1);
        let program = program.as_ref().to_string_lossy().into_owned();
        let args: Vec<&str> = args.to_vec();
        let argv = match self.host {
            Network::Denied => denied_argv(self.ports, &program, &args),
            Network::NotDenied => std::iter::once(program.clone())
                .chain(args.iter().map(|arg| (*arg).to_string()))
                .collect(),
        };
        let mut command = self.scratch.command(&argv[0]);
        command.args(&argv[1..]);
        command.env_clear();
        command.env("HOME", self.scratch.home());
        command.env("PATH", std::env::var_os("PATH").unwrap_or_default());
        command.env("TMPDIR", self.scratch.tmp());
        command.env(
            "LANG",
            std::env::var_os("LANG").unwrap_or_else(|| "C".into()),
        );
        if self.harness == HarnessKind::Codex {
            command.env("CODEX_HOME", self.scratch.codex_home());
        }
        if let Some(dir) = self.working_dir {
            command.current_dir(dir);
        }
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let readers = child
            .stdout
            .take()
            .zip(child.stderr.take())
            .map(|(out, err)| {
                (
                    thread::spawn(move || drain(out)),
                    thread::spawn(move || drain(err)),
                )
            });
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                // A grandchild may still hold the pipes, so the readers are left to finish alone.
                let _ = child.kill();
                let _ = child.wait();
                self.timed_out.set(true);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the start timed out",
                ));
            }
            thread::sleep(POLL);
        };
        let (stdout, stderr) = match readers {
            Some((out, err)) => (
                out.join().unwrap_or_default(),
                err.join().unwrap_or_default(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }

    /// The first line `<binary> --version` prints, from stdout or else stderr.
    /// The query is a start like any other (profile, environment, home and
    /// timeout) but is not counted as a claim start.
    fn version(&self, binary: &Path) -> Result<String, NotRun> {
        let starts = self.starts.get();
        let output = self.run(binary, &["--version"]);
        self.starts.set(starts);
        let output = output.map_err(|err| {
            NotRun::new(Unmeasured::Broken(format!(
                "`{} --version` did not run: {err}",
                binary.display()
            )))
        })?;
        if !output.status.success() {
            return Err(NotRun::new(Unmeasured::Broken(format!(
                "`{} --version` exited with {}",
                binary.display(),
                output.status
            ))));
        }
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        if text.trim().is_empty() {
            text = String::from_utf8_lossy(&output.stderr).into_owned();
        }
        Ok(text.lines().next().unwrap_or("").trim().to_string())
    }

    /// `Err` when a start was killed at the timeout.
    fn check_timeout(&self, timeout: Duration) -> Result<(), NotRun> {
        if self.timed_out.get() {
            return Err(NotRun::new(Unmeasured::Broken(format!(
                "timed out after {} s",
                timeout.as_secs()
            ))));
        }
        Ok(())
    }

    /// How many processes this launcher has started.
    pub fn starts(&self) -> usize {
        self.starts.get()
    }

    /// The directory the harness reads its own files from: the scratch codex
    /// home for codex, the scratch home for the others. A claim writes its
    /// fixture files here; only starting a process goes through the launcher.
    pub fn harness_home(&self) -> &Path {
        match self.harness {
            HarnessKind::Codex => self.scratch.codex_home(),
            HarnessKind::ClaudeCode | HarnessKind::Goose => self.scratch.home(),
        }
    }

    /// The scratch home's root, for a probe that writes its own files.
    pub fn scratch_root(&self) -> &Path {
        self.scratch.root()
    }
}

/// Looks for `name` on `search_path` (or on `PATH` when `None`) and returns
/// the first executable file. Nothing is started.
fn find_binary(name: &str, search_path: Option<&OsStr>) -> Result<PathBuf, NotRun> {
    let search = match search_path {
        Some(path) => path.to_os_string(),
        None => std::env::var_os("PATH").unwrap_or_default(),
    };
    std::env::split_paths(&search)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
        .ok_or_else(|| {
            NotRun::new(Unmeasured::Broken(format!(
                "`{name}` is not on the search path"
            )))
        })
}

/// Reads a pipe to its end.
fn drain(mut pipe: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    // A read error ends the capture with what arrived.
    let _ = pipe.read_to_end(&mut bytes);
    bytes
}

impl fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unmeasured::NeedsCredentials => f.write_str("needs credentials"),
            Unmeasured::NeedsNetwork => f.write_str("needs network"),
            Unmeasured::Broken(text) => f.write_str(text),
        }
    }
}

impl NotRun {
    fn new(kind: Unmeasured) -> NotRun {
        let text = kind.to_string();
        NotRun { kind, text }
    }

    /// The kind of reason.
    pub fn kind(&self) -> &Unmeasured {
        &self.kind
    }

    /// The reason, without the `not run:` prefix.
    pub fn reason(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for NotRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not run: {}", self.text)
    }
}

/// Runs one probe. The control runs first; when it fails, the claim is not run
/// and the probe is `NotRun`. A claim that holds is `Passed`, one that does not
/// is `Failed`, and one that cannot be measured is `NotRun`.
pub fn run<C, K>(
    spec: &Spec<'_>,
    scratch: &ScratchHome,
    today: Date,
    control: C,
    claim: K,
) -> Result<Fragment, NotRun>
where
    C: FnOnce(&Harness, &Launcher<'_>) -> Result<(), String>,
    K: FnOnce(&Harness, &Launcher<'_>) -> Result<bool, Unmeasured>,
{
    run_with_host_state(host_state(), spec, scratch, today, control, claim)
}

/// As [`run`], on a host that is taken to deny the network or not. This is the
/// seam a test uses to check what the fragment says on a host that cannot.
pub fn run_with_host_state<C, K>(
    host: Network,
    spec: &Spec<'_>,
    scratch: &ScratchHome,
    today: Date,
    control: C,
    claim: K,
) -> Result<Fragment, NotRun>
where
    C: FnOnce(&Harness, &Launcher<'_>) -> Result<(), String>,
    K: FnOnce(&Harness, &Launcher<'_>) -> Result<bool, Unmeasured>,
{
    let launcher = Launcher {
        scratch,
        host,
        ports: spec.localhost_ports,
        timeout: spec.timeout,
        harness: spec.harness,
        working_dir: spec.working_dir,
        starts: Cell::new(0),
        timed_out: Cell::new(false),
    };
    let path = find_binary(spec.binary, spec.search_path)?;
    // The version query is a start of the harness: it goes through the launcher.
    let version_line = launcher.version(&path);
    launcher.check_timeout(spec.timeout)?;
    let version_line = version_line?;
    let Some(version) = bare_version(&version_line) else {
        return Err(NotRun::new(Unmeasured::Broken(format!(
            "`{} --version` printed no version number",
            spec.binary
        ))));
    };
    let harness = Harness { path, version };

    let controlled = control(&harness, &launcher);
    // Any start the launcher killed reads as a timeout, the control's included.
    launcher.check_timeout(spec.timeout)?;
    controlled
        .map_err(|text| NotRun::new(Unmeasured::Broken(format!("the control failed: {text}"))))?;
    // The control's starts do not count: the claim must start the harness itself.
    let started_before_claim = launcher.starts();
    let result = claim(&harness, &launcher);
    // A timed-out start ends the probe however the claim took it.
    launcher.check_timeout(spec.timeout)?;
    let held = result.map_err(NotRun::new)?;
    if launcher.starts() == started_before_claim {
        return Err(NotRun::new(Unmeasured::Broken(
            "the claim started no harness".to_string(),
        )));
    }

    let outcome = if held {
        Outcome::Passed
    } else {
        Outcome::Failed
    };
    Fragment::new(&harness.version, outcome, today, host)
        .map_err(|err| NotRun::new(Unmeasured::Broken(err.to_string())))
}

/// Runs one probe and panics with the `not run:` message when it cannot run,
/// so a maintainer's `--ignored` run never reads an unrun probe as ok. The
/// fragment is printed on stdout.
pub fn run_or_panic<C, K>(
    spec: &Spec<'_>,
    scratch: &ScratchHome,
    today: Date,
    control: C,
    claim: K,
) -> Fragment
where
    C: FnOnce(&Harness, &Launcher<'_>) -> Result<(), String>,
    K: FnOnce(&Harness, &Launcher<'_>) -> Result<bool, Unmeasured>,
{
    match run(spec, scratch, today, control, claim) {
        Ok(fragment) => {
            println!("probe {}: {}", spec.name, fragment.render());
            fragment
        }
        Err(not_run) => panic!("{not_run}"),
    }
}
