//! The usher command line: the `inventory` verb (Story 1.5), the `map` verb (Story 1.6) and the `tools` verb
//! (Story 2.1). A driving adapter over
//! the ports in `usher-core`; `crates/usher` hands `usher <command>` to it and holds no
//! logic of its own.

#![forbid(unsafe_code)]

mod check;
mod inventory;
mod map;
mod time;
mod tools;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use usher_core::{SystemRoot, UsherError};

pub use check::{CheckInputs, run_tools_checked};
pub use inventory::{inventory, inventory_with};
pub use map::{map, map_with};
use tools::check_tools_args;
pub use tools::{ToolsContext, read_brew, read_mise, read_tools, run_tools};

/// The launch variables the verb asked for, as a name-to-value lookup. In production
/// [`LaunchEnvironment::from_process`] fills it with the variables knowledge names and
/// nothing else, so no other part of the process environment is held.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchEnvironment {
    values: BTreeMap<String, String>,
}

impl LaunchEnvironment {
    /// A lookup holding exactly these pairs, for tests.
    pub fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        LaunchEnvironment {
            values: pairs
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect(),
        }
    }

    /// Reads the named variables from the process environment. A variable that is unset
    /// is absent; one that is set to text that is not valid UTF-8 is refused, naming the
    /// variable and never its value.
    pub fn from_process(names: &[&str]) -> Result<Self, UsherError> {
        Self::from_lookup(names, |name| std::env::var_os(name))
    }

    /// As [`LaunchEnvironment::from_process`], over any lookup, so a test can hand in
    /// values a process environment cannot be made to hold. The lookup is asked for
    /// each of `names` and nothing else.
    pub fn from_lookup(
        names: &[&str],
        lookup: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, UsherError> {
        let mut values = BTreeMap::new();
        for name in names {
            let Some(raw) = lookup(name) else { continue };
            let Ok(text) = raw.into_string() else {
                return Err(UsherError::new(
                    "read the launch environment",
                    format!("the value of {name} is valid UTF-8 text"),
                    format!("{name} is set to text that is not valid UTF-8"),
                    format!(
                        "set {name} to valid UTF-8 text or unset it, then run `usher inventory` again"
                    ),
                ));
            };
            values.insert((*name).to_string(), text);
        }
        Ok(LaunchEnvironment { values })
    }

    /// Records that `name` is set, without keeping its value: the stored text is a fixed
    /// marker, so a variable that only the seat reads is known to be set and never read.
    pub(crate) fn mark_set(&mut self, name: &str) {
        self.values.insert(name.to_string(), "set".to_string());
    }

    /// The value of `name`, when it was kept.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }
}

/// Everything `usher inventory` reads from the process, named so tests can pass their
/// own. In production [`InventoryEnv::from_process`] fills it.
#[derive(Debug, Clone)]
pub struct InventoryEnv {
    /// The host id.
    pub host: String,
    /// The OS user's name.
    pub user: String,
    /// The OS user's account home, for `${HOME}`.
    pub home: PathBuf,
    /// The directory the command runs in: the launch directory.
    pub launch_dir: PathBuf,
    /// The launch environment's variables that harness knowledge names.
    pub launch: LaunchEnvironment,
    /// The launch environment's `PATH`.
    pub path: Option<OsString>,
    /// The state directory the store lives in.
    pub state_dir: PathBuf,
    /// Now, as `YYYY-MM-DDTHH:MM:SSZ`, for the run record.
    pub now: String,
    /// The platform whose sources are read: the build's own in production.
    pub platform: usher_knowledge::Platform,
}

impl InventoryEnv {
    /// Reads the environment of this process: the host, the account the process runs as,
    /// the launch directory, the launch variables knowledge names, `PATH` and the clock.
    pub fn from_process() -> Result<Self, UsherError> {
        inventory::env_from_process()
    }
}

/// The system root the `inventory` verb builds its adapter with: the host's own.
pub fn inventory_system_root() -> SystemRoot {
    SystemRoot::host()
}

/// The platform the `inventory` verb reads sources for: the build's own, with WSL as
/// Linux.
pub fn inventory_platform() -> usher_knowledge::Platform {
    if cfg!(target_os = "macos") {
        usher_knowledge::Platform::Macos
    } else if cfg!(target_os = "windows") {
        usher_knowledge::Platform::Windows
    } else {
        usher_knowledge::Platform::Linux
    }
}

const NO_ARGUMENTS: &str = "usher inventory takes no arguments";
const INVENTORY_NEXT: &str = "run `usher inventory`";
const MAP_USAGE: &str = "run `usher map <directory>`";
const COMMANDS_NEXT: &str =
    "run `usher inventory`, `usher map <directory>`, `usher tools` or `usher --version`";

/// A command the arguments name, once they are checked.
enum Command {
    Inventory,
    Map(PathBuf),
    Tools,
}

/// Checks the arguments of a command before anything is read, and says which verb they
/// name.
fn parse_command(args: &[String]) -> Result<Command, UsherError> {
    match args.first().map(String::as_str) {
        Some("inventory") if args.len() == 1 => Ok(Command::Inventory),
        Some("tools") => check_tools_args(args).map(|()| Command::Tools),
        Some("inventory") => Err(UsherError::new(
            "run inventory",
            "the verb takes no arguments",
            format!(
                "{NO_ARGUMENTS}; got `{}`",
                args[1..].join(" ").escape_debug()
            ),
            INVENTORY_NEXT,
        )),
        Some("map") if args.len() == 2 => Ok(Command::Map(PathBuf::from(&args[1]))),
        Some("map") => Err(UsherError::new(
            "run map",
            "the verb takes one directory",
            if args.len() == 1 {
                "usher map takes one directory; got none".to_string()
            } else {
                format!(
                    "usher map takes one directory; got `{}`",
                    args[1..].join(" ").escape_debug()
                )
            },
            MAP_USAGE,
        )),
        Some(other) => Err(UsherError::new(
            "select command",
            "the command is one this build has",
            format!("`{}` is not a usher command", other.escape_debug()),
            COMMANDS_NEXT,
        )),
        None => Err(UsherError::new(
            "select command",
            "a command was given",
            "no command",
            COMMANDS_NEXT,
        )),
    }
}

/// Hands one command and its arguments to its verb.
pub fn run(args: &[String], env: &InventoryEnv) -> Result<String, UsherError> {
    match parse_command(args)? {
        Command::Inventory => inventory(env, inventory_system_root()),
        Command::Map(dir) => map(env, &dir, inventory_system_root()),
        Command::Tools => tools_with_check(args, env),
    }
}

/// The `tools` verb as a person runs it: the installers' files, then the behind-check
/// through the one real runner.
fn tools_with_check(args: &[String], env: &InventoryEnv) -> Result<String, UsherError> {
    // The child's `HOME` is the account home the paths above are resolved from, so brew
    // answers from the same cache whose age is judged.
    let parent = usher_runner::ENV_ALLOWLIST
        .iter()
        .filter_map(|name| {
            let value = if *name == "HOME" {
                Some(env.home.to_string_lossy().into_owned())
            } else {
                std::env::var(name).ok()
            };
            value.map(|value| ((*name).to_string(), value))
        })
        .collect();
    let runner = usher_runner::ProcessRunner::with_parent_environment(parent);
    let switch_env = std::env::var_os(usher_core::BEHIND_CHECK_ENV)
        .map(|value| value.to_string_lossy().into_owned());
    let search_path = std::env::var_os("PATH");
    run_tools_checked(
        args,
        &ToolsContext {
            specs: usher_core::tool_specs(),
            paths: installer_paths(env),
        },
        &CheckInputs {
            state_dir: &env.state_dir,
            switch_env: switch_env.as_deref(),
            search_path: search_path.as_deref(),
            runner: &runner,
        },
    )
}

/// The installers' files alone, with no behind-check, over installer paths the caller
/// gives, so a test reads scratch state and starts no installer.
pub fn run_with_installers(
    args: &[String],
    env: &InventoryEnv,
    paths: &usher_core::InstallerPaths,
) -> Result<String, UsherError> {
    let _ = env;
    parse_command(args)?;
    run_tools(
        args,
        &ToolsContext {
            specs: usher_core::tool_specs(),
            paths: paths.clone(),
        },
    )
}

/// The installer variables the `tools` verb reads from the process, and nothing else.
const INSTALLER_VARIABLES: [&str; 9] = [
    "HOMEBREW_REPOSITORY",
    "HOMEBREW_PREFIX",
    "HOMEBREW_CACHE",
    "MISE_DATA_DIR",
    "MISE_CACHE_DIR",
    "MISE_STATE_DIR",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
];

/// Where the installers keep their state on this host, found from the account home and
/// the installer variables.
fn installer_paths(env: &InventoryEnv) -> usher_core::InstallerPaths {
    let get = |name: &str| {
        if name == "HOME" {
            Some(env.home.to_string_lossy().into_owned())
        } else if INSTALLER_VARIABLES.contains(&name) {
            std::env::var(name).ok()
        } else {
            None
        }
    };
    usher_core::InstallerPaths::resolve(
        get,
        |path| path.exists(),
        env.platform == usher_knowledge::Platform::Macos,
    )
}

/// As [`run`], reading the environment from this process after the arguments check out,
/// so a refused argument list reads nothing.
pub fn run_process(args: &[String]) -> Result<String, UsherError> {
    parse_command(args)?;
    run(args, &InventoryEnv::from_process()?)
}
