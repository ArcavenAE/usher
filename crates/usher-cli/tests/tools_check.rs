//! Story 2.1, part 3: `usher tools` with the behind-check filled in. The runner is a fake
//! that records what it was asked, so no installer runs and no network is used. Every file
//! is in a scratch home.
//!
//! Rulings the tests encode: I-1094 (the switch and its override), and director's two
//! rulings of 2026-12-22 (the switch is read from `config.toml` in the state directory, and
//! brew's cache file is the single `packages.*.jws.json` under `<cache>/api/internal`).

use std::{
    cell::RefCell,
    fs::{self, File},
    os::unix::fs::symlink,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use usher_cli::{CheckInputs, ToolsContext, run_tools_checked};
use usher_core::{
    BrewPaths, Installer, InstallerPaths, Recorded, RunOutput, Runner, ToolSpec, UsherError,
    no_update_env,
};
use usher_testkit::ScratchHome;

const BREW_QUERY: &str = "brew outdated --json=v2";
const OFF_REASON: &str = "unknown (the version check is off)";
const NONE_OUTDATED: &str = r#"{"formulae":[],"casks":[]}"#;
const GOOSE_OUTDATED: &str = r#"{"formulae":[{"name":"block-goose-cli","installed_versions":["1.2.3"],"current_version":"1.3.0"}],"casks":[]}"#;

/// One call the fake saw: the command line and the environment it carried.
type Call = (String, Vec<(String, String)>);

struct FakeRunner {
    brew_stdout: &'static str,
    mise_latest: &'static str,
    calls: RefCell<Vec<Call>>,
}

impl FakeRunner {
    fn new(brew_stdout: &'static str, mise_latest: &'static str) -> Self {
        Self {
            brew_stdout,
            mise_latest,
            calls: RefCell::new(Vec::new()),
        }
    }

    fn commands(&self) -> Vec<String> {
        self.calls.borrow().iter().map(|(c, _)| c.clone()).collect()
    }
}

impl Runner for FakeRunner {
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String> {
        let env = env
            .iter()
            .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
            .collect();
        self.calls.borrow_mut().push((argv.join(" "), env));
        let stdout = if argv.first() == Some(&"brew") {
            self.brew_stdout.to_string()
        } else {
            format!("{}\n", self.mise_latest)
        };
        Ok(RunOutput { status: 0, stdout })
    }
}

fn spec(name: &'static str, installer: Installer, package: &'static str) -> ToolSpec {
    ToolSpec {
        name,
        install: Some(Recorded { installer, package }),
    }
}

/// goose from brew, codex from mise, one tool with no recorded installer between them,
/// and one brew tool that is not installed.
fn specs() -> Vec<ToolSpec> {
    vec![
        spec("goose", Installer::Brew, "block-goose-cli"),
        ToolSpec {
            name: "director",
            install: None,
        },
        spec("codex", Installer::Mise, "codex"),
        spec("kos", Installer::Brew, "arcavenae/tap/kos"),
    ]
}

struct Rig {
    scratch: ScratchHome,
    context: ToolsContext,
    search_path: Option<std::ffi::OsString>,
}

impl Rig {
    /// Brew with goose 1.2.3, mise with codex 0.160.0, and one fresh cache file.
    fn new() -> Self {
        let rig = Self::without_cache_file();
        rig.cache_file("packages.arm64_tahoe.jws.json", Duration::ZERO);
        rig
    }

    fn without_cache_file() -> Self {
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
        let codex = root.join("mise/data/installs/codex");
        fs::create_dir_all(codex.join("0.160.0")).expect("mise install");
        fs::write(
            codex.join(".mise.backend.toml"),
            "short = \"codex\"\nfull = \"aqua:openai/codex\"\n",
        )
        .expect("backend file");
        let context = ToolsContext {
            specs: specs(),
            paths: InstallerPaths {
                brew: Some(BrewPaths {
                    repository: brew.clone(),
                    prefix: brew,
                    cache: root.join("brew-cache"),
                }),
                brew_candidates: vec![],
                mise_data: root.join("mise/data"),
                mise_cache: root.join("mise/cache"),
                mise_state: root.join("mise/state"),
            },
        };
        Self {
            scratch,
            context,
            search_path: None,
        }
    }

    fn cache_file(&self, name: &str, age: Duration) {
        let dir = self.scratch.root().join("brew-cache/api/internal");
        fs::create_dir_all(&dir).expect("cache dir");
        let file = File::create(dir.join(name)).expect("cache file");
        file.set_modified(SystemTime::now() - age).expect("mtime");
    }

    fn state_dir(&self) -> PathBuf {
        self.scratch.root().join("state")
    }

    fn config(&self, text: &str) -> PathBuf {
        fs::create_dir_all(self.state_dir()).expect("state dir");
        let path = self.state_dir().join("config.toml");
        fs::write(&path, text).expect("config");
        path
    }

    fn run_args(
        &self,
        args: &[&str],
        switch_env: Option<&str>,
        runner: &FakeRunner,
    ) -> Result<String, UsherError> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        let state_dir = self.state_dir();
        run_tools_checked(
            &args,
            &self.context,
            &CheckInputs {
                state_dir: &state_dir,
                switch_env,
                search_path: self.search_path.as_deref(),
                runner,
            },
        )
    }

    fn run(&self, switch_env: Option<&str>, runner: &FakeRunner) -> String {
        self.run_args(&["tools"], switch_env, runner)
            .expect("the verb prints rows")
    }
}

/// The printed line that starts with `name`.
fn line<'a>(out: &'a str, name: &str) -> &'a str {
    out.lines()
        .find(|line| line.starts_with(name))
        .unwrap_or_else(|| panic!("no `{name}` row in:\n{out}"))
}

#[test]
fn a_behind_formula_shows_the_source_version_and_brews_update_command() {
    let rig = Rig::new();
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    assert_eq!(
        line(&out, "goose"),
        "goose  installed  brew homebrew/core  1.2.3  1.3.0  behind",
        "{out}"
    );
    assert!(
        out.contains("update: brew upgrade block-goose-cli  (source brew)"),
        "{out}"
    );
}

#[test]
fn an_up_to_date_formula_and_mise_tool_read_current() {
    let rig = Rig::new();
    let out = rig.run(None, &FakeRunner::new(NONE_OUTDATED, "0.160.0"));
    assert!(
        line(&out, "goose").ends_with("1.2.3  1.2.3  current"),
        "{out}"
    );
    assert!(
        line(&out, "codex").ends_with("0.160.0  0.160.0  current"),
        "{out}"
    );
}

#[test]
fn a_newer_mise_version_reads_behind_with_mises_update_command() {
    let rig = Rig::new();
    let out = rig.run(None, &FakeRunner::new(NONE_OUTDATED, "0.161.0"));
    assert!(
        line(&out, "codex").ends_with("0.160.0  0.161.0  behind"),
        "{out}"
    );
    assert!(
        out.contains("update: mise upgrade codex  (source mise)"),
        "{out}"
    );
}

#[test]
fn brew_is_asked_once_with_its_no_update_variables_and_mise_once_per_installed_tool() {
    let rig = Rig::new();
    let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
    rig.run(None, &runner);
    assert_eq!(runner.commands(), [BREW_QUERY, "mise latest codex"]);
    let brew_env: Vec<(String, String)> = no_update_env(Installer::Brew)
        .iter()
        .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
        .collect();
    assert_eq!(runner.calls.borrow()[0].1, brew_env);
    assert!(runner.calls.borrow()[1].1.is_empty());
}

#[test]
fn rows_the_check_does_not_apply_to_keep_their_place_and_text() {
    let rig = Rig::new();
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    let names: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with(' '))
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(names, ["goose", "director", "codex", "kos"], "{out}");
    assert!(
        line(&out, "director").ends_with("unknown (no installer recorded)"),
        "{out}"
    );
    assert!(line(&out, "kos").contains("kos  missing  brew"), "{out}");
    assert!(
        out.contains("install: brew install arcavenae/tap/kos  (source brew)"),
        "{out}"
    );
}

#[test]
fn off_in_the_config_file_runs_nothing_and_reads_unknown() {
    let rig = Rig::new();
    rig.config("[tools]\nbehind_check = \"off\"\n");
    let runner = FakeRunner::new(GOOSE_OUTDATED, "0.161.0");
    let out = rig.run(None, &runner);
    assert!(line(&out, "goose").ends_with(OFF_REASON), "{out}");
    assert!(line(&out, "codex").ends_with(OFF_REASON), "{out}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

#[test]
fn off_in_the_environment_runs_nothing_with_no_config_file() {
    let rig = Rig::new();
    let runner = FakeRunner::new(GOOSE_OUTDATED, "0.161.0");
    let out = rig.run(Some("off"), &runner);
    assert!(line(&out, "goose").ends_with(OFF_REASON), "{out}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

#[test]
fn the_environment_overrides_the_config_file() {
    let rig = Rig::new();
    rig.config("[tools]\nbehind_check = \"off\"\n");
    let out = rig.run(Some("on"), &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    assert!(line(&out, "goose").ends_with("behind"), "{out}");
}

#[test]
fn an_absent_config_file_means_on_and_nothing_is_created() {
    let rig = Rig::new();
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    assert!(line(&out, "goose").ends_with("behind"), "{out}");
    assert!(!rig.state_dir().exists(), "the state directory was created");
}

#[test]
fn a_config_value_other_than_on_or_off_is_an_error_and_nothing_runs() {
    for text in [
        "[tools]\nbehind_check = \"sometimes\"\n",
        "[tools]\nbehind_check = false\n",
    ] {
        let rig = Rig::new();
        rig.config(text);
        let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
        let err = rig
            .run_args(&["tools"], None, &runner)
            .expect_err("a value that is not on or off must be refused");
        assert!(err.to_string().contains("tools.behind_check"), "{err}");
        assert!(runner.commands().is_empty(), "{:?}", runner.commands());
    }
}

#[test]
fn a_bad_environment_value_is_an_error_naming_it_and_nothing_runs() {
    let rig = Rig::new();
    rig.config("[tools]\nbehind_check = \"on\"\n");
    let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
    let err = rig
        .run_args(&["tools"], Some("sometimes"), &runner)
        .expect_err("a value that is not on or off must be refused");
    let shown = err.to_string();
    assert!(shown.contains("USHER_BEHIND_CHECK"), "{shown}");
    assert!(shown.contains("sometimes"), "{shown}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

#[test]
fn a_config_file_without_the_key_means_on() {
    for text in [
        "",
        "[tools]\n",
        "[tools]\nother = \"off\"\n",
        "[report]\nbehind_check = \"off\"\n",
    ] {
        let rig = Rig::new();
        rig.config(text);
        let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
        assert!(line(&out, "goose").ends_with("behind"), "{text:?}:\n{out}");
    }
}

#[test]
fn a_tools_entry_that_is_not_a_table_is_an_error_and_nothing_runs() {
    let rig = Rig::new();
    rig.config("tools = \"off\"\n");
    let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
    let err = rig
        .run_args(&["tools"], None, &runner)
        .expect_err("a `tools` entry that cannot hold the key must not read as on");
    assert!(err.to_string().contains("tools.behind_check"), "{err}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

#[test]
fn a_config_file_that_is_not_toml_is_an_error_naming_the_file() {
    let rig = Rig::new();
    let path = rig.config("[tools\n");
    let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
    let err = rig
        .run_args(&["tools"], None, &runner)
        .expect_err("a file that cannot be parsed must not read as on");
    assert!(err.to_string().contains(&*path.to_string_lossy()), "{err}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

#[test]
fn a_stale_brew_cache_file_reads_unknown_for_brew_and_leaves_mise() {
    let rig = Rig::without_cache_file();
    rig.cache_file(
        "packages.arm64_tahoe.jws.json",
        Duration::from_secs(172_800),
    );
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.161.0"));
    let goose = line(&out, "goose");
    assert!(
        goose.contains("unknown (") && goose.contains("stale"),
        "{out}"
    );
    assert!(line(&out, "codex").ends_with("behind"), "{out}");
}

#[test]
fn no_brew_cache_file_reads_unknown_and_says_none_was_found() {
    let rig = Rig::without_cache_file();
    let out = rig.run(None, &FakeRunner::new(NONE_OUTDATED, "0.161.0"));
    let goose = line(&out, "goose");
    assert!(
        goose.contains("unknown (") && goose.contains("no packages.*.jws.json"),
        "{out}"
    );
    assert!(line(&out, "codex").ends_with("behind"), "{out}");
}

#[test]
fn several_brew_cache_files_read_unknown_and_say_so() {
    let rig = Rig::new();
    rig.cache_file("packages.arm64_sequoia.jws.json", Duration::ZERO);
    let out = rig.run(None, &FakeRunner::new(NONE_OUTDATED, "0.160.0"));
    let goose = line(&out, "goose");
    assert!(
        goose.contains("unknown (") && goose.contains("more than one packages.*.jws.json"),
        "{out}"
    );
}

#[test]
fn files_of_other_names_in_brews_cache_do_not_count() {
    let rig = Rig::new();
    for name in [
        "formula.jws.json",
        "packages.arm64_tahoe.jws.json.tmp",
        "packages.jws.json",
    ] {
        rig.cache_file(name, Duration::from_secs(172_800));
    }
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    assert!(line(&out, "goose").ends_with("behind"), "{out}");
}

#[test]
fn an_extra_argument_is_refused_before_anything_runs() {
    let rig = Rig::new();
    let runner = FakeRunner::new(NONE_OUTDATED, "0.160.0");
    let err = rig
        .run_args(&["tools", "extra"], None, &runner)
        .expect_err("an argument must be refused");
    assert!(err.to_string().contains("extra"), "{err}");
    assert!(runner.commands().is_empty(), "{:?}", runner.commands());
}

/// A directory holding an executable `brew`, as a `PATH` entry.
fn bin_with_brew(dir: PathBuf) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(&dir).expect("bin");
    let brew = dir.join("brew");
    fs::write(&brew, "#!/bin/sh\n").expect("brew");
    fs::set_permissions(&brew, fs::Permissions::from_mode(0o755)).expect("executable");
    dir.into_os_string()
}

#[test]
fn a_brew_on_path_outside_the_read_prefix_reads_unknown_for_brew_and_is_not_asked() {
    let mut rig = Rig::new();
    rig.search_path = Some(bin_with_brew(rig.scratch.root().join("other/bin")));
    let runner = FakeRunner::new(GOOSE_OUTDATED, "0.160.0");
    let out = rig.run(None, &runner);
    assert!(line(&out, "goose").contains("unknown ("), "{out}");
    assert!(line(&out, "codex").ends_with("current"), "{out}");
    assert_eq!(runner.commands(), vec!["mise latest codex".to_string()]);
}

#[test]
fn the_brew_under_the_read_prefix_is_asked() {
    let mut rig = Rig::new();
    rig.search_path = Some(bin_with_brew(rig.scratch.root().join("brew/bin")));
    let out = rig.run(None, &FakeRunner::new(GOOSE_OUTDATED, "0.160.0"));
    assert!(line(&out, "goose").ends_with("behind"), "{out}");
}
