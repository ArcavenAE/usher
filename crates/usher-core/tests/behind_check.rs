//! Story 2.1, part 2: the behind-check, under operator ruling I-1094 and director ruling
//! 01M98X7109.
//!
//! The installer makes its own network calls and usher sends nothing itself. Being absent
//! from an installer's outdated list is not evidence that a tool is current: a tool reads
//! current only on a positive sign that the installer reached its source, and otherwise
//! reads unknown, never current. For mise the sign is a version printed by
//! `mise latest <tool>`, asked once per tool. For brew the sign is a fresh API cache: the
//! answer of `brew outdated --json=v2` counts only while brew's own API cache is younger
//! than a bound. An installer command that exits nonzero (brew) is an error row naming
//! the command and its exit status.
//!
//! The runner and the cache are fakes held in memory: no test starts a process, reads a
//! file or touches a network. The check takes the cache path and the freshness bound as
//! inputs, so most tests pass their own; the ruled values are pinned by the tests of
//! `brew_api_cache_path` and `BrewApi::standard`.

use std::{cell::RefCell, path::Path, time::Duration};

use usher_core::{
    ApiCache, BEHIND_CHECK_ENV, BEHIND_CHECK_KEY, BREW_API_BOUND, BREW_API_CACHE_TEMPLATE, BrewApi,
    CheckSwitch, HintKind, InstallState, Installer, Reading, Recorded, RunOutput, Runner, ToolRow,
    Verdict, brew_api_cache_path, check_rows, command_text, query_env, resolve_switch,
};

const NOT_RUN: &str = "version check not run";

const SIDESHOW: Recorded = Recorded {
    installer: Installer::Brew,
    package: "arcavenae/tap/sideshow",
};
const KOS: Recorded = Recorded {
    installer: Installer::Brew,
    package: "arcavenae/tap/kos",
};
/// A formula of brew's own core tap, which the API cache covers.
const CORE: Recorded = Recorded {
    installer: Installer::Brew,
    package: "block-goose-cli",
};
const CODEX: Recorded = Recorded {
    installer: Installer::Mise,
    package: "codex",
};
const BEADS: Recorded = Recorded {
    installer: Installer::Mise,
    package: "github:steveyegge/beads",
};

const BREW_ARGV: [&str; 3] = ["brew", "outdated", "--json=v2"];

/// The cache file the tests ask about. The real file name carries the host's bottle tag;
/// the check takes the path as an input.
const CACHE_PATH: &str = "/cache/api/internal/packages.arm64_tahoe.jws.json";

/// The freshness bound the tests pass in: 86400 seconds, director's ruling 01M98XQ9GY.
/// It matches brew's default auto-update interval, `HOMEBREW_AUTO_UPDATE_SECS`, whose
/// default is 86400 (`Library/Homebrew/env_config.rb:115-129`, the default at `:128`), so
/// a person who runs brew normally stays fresh and an idle cache reads unknown. The check
/// still takes the bound as an input.
const BOUND: Duration = Duration::from_secs(86_400);

/// `brew outdated --json=v2` as Homebrew 7.0.17 printed it (recorded 2026-12-07, tap
/// formulae shown by full name, the pinned and the unpinned entry), cut to three entries.
const BREW_SIDESHOW_OUTDATED: &str = r#"{"formulae":[{"name":"arcavenae/tap/jr-a","installed_versions":["alpha-20261020.1"],"current_version":"alpha-20261117.2","pinned":false,"pinned_version":null},{"name":"nats-io/nats-tools/nats","installed_versions":["0.5.0"],"current_version":"0.5.2","pinned":false,"pinned_version":null},{"name":"arcavenae/tap/sideshow","installed_versions":["1.2.0"],"current_version":"1.3.0","pinned":false,"pinned_version":null}],"casks":[]}"#;

/// What it prints when nothing is outdated.
const BREW_NOTHING_OUTDATED: &str = r#"{"formulae":[],"casks":[]}"#;

/// The same formula name under another tap: not the recorded package.
const BREW_OTHER_TAP_OUTDATED: &str = r#"{"formulae":[{"name":"othertap/tap/sideshow","installed_versions":["1.2.0"],"current_version":"9.9.9","pinned":false,"pinned_version":null}],"casks":[]}"#;

type Call = (Vec<String>, Vec<(String, String)>);

/// A runner that answers from fixed results and records every call. A mise answer is
/// looked up by the tool argument of `mise latest <tool>`.
struct FakeRunner {
    brew: Result<RunOutput, String>,
    mise: Vec<(String, Result<RunOutput, String>)>,
    calls: RefCell<Vec<Call>>,
}

fn printed(stdout: &str) -> Result<RunOutput, String> {
    Ok(RunOutput {
        status: 0,
        stdout: stdout.to_string(),
    })
}

fn exited(status: i32, stdout: &str) -> Result<RunOutput, String> {
    Ok(RunOutput {
        status,
        stdout: stdout.to_string(),
    })
}

impl FakeRunner {
    fn new(brew: Result<RunOutput, String>, mise: Vec<(&str, Result<RunOutput, String>)>) -> Self {
        Self {
            brew,
            mise: mise
                .into_iter()
                .map(|(tool, out)| (tool.to_string(), out))
                .collect(),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn brew_printing(stdout: &str) -> Self {
        Self::new(printed(stdout), Vec::new())
    }

    fn mise_answering(tool: &str, answer: Result<RunOutput, String>) -> Self {
        Self::new(printed(BREW_NOTHING_OUTDATED), vec![(tool, answer)])
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn argvs(&self) -> Vec<Vec<String>> {
        self.calls().into_iter().map(|(argv, _)| argv).collect()
    }
}

impl Runner for FakeRunner {
    fn run(&self, argv: &[&str], env: &[(&str, &str)]) -> Result<RunOutput, String> {
        self.calls.borrow_mut().push((
            argv.iter().map(|a| (*a).to_string()).collect(),
            env.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        ));
        match argv {
            ["brew", ..] => self.brew.clone(),
            ["mise", "latest", tool] => self
                .mise
                .iter()
                .find(|(name, _)| name == tool)
                .map(|(_, out)| out.clone())
                .unwrap_or_else(|| panic!("the check asked mise about an unexpected tool: {tool}")),
            other => panic!("the check ran an unexpected command: {other:?}"),
        }
    }
}

/// A cache whose file has a fixed age (or cannot be read), recording every path asked.
struct FakeCache {
    age: Result<Duration, String>,
    asked: RefCell<Vec<String>>,
}

impl FakeCache {
    fn aged(age: Duration) -> Self {
        Self {
            age: Ok(age),
            asked: RefCell::new(Vec::new()),
        }
    }

    fn fresh() -> Self {
        Self::aged(Duration::from_secs(60))
    }

    fn unreadable(cause: &str) -> Self {
        Self {
            age: Err(cause.to_string()),
            asked: RefCell::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }
}

impl ApiCache for FakeCache {
    fn age(&self, path: &Path) -> Result<Duration, String> {
        self.asked.borrow_mut().push(path.display().to_string());
        self.age.clone()
    }
}

fn installed_row(name: &str, version: &str) -> ToolRow {
    ToolRow {
        name: name.to_string(),
        state: InstallState::Installed,
        source: "installer".to_string(),
        installed: Reading::Known(version.to_string()),
        current: Reading::Unknown(NOT_RUN.to_string()),
        verdict: Verdict::Unknown(NOT_RUN.to_string()),
        error: None,
        hint: None,
    }
}

fn many(
    rows: Vec<(ToolRow, Recorded)>,
    switch: CheckSwitch,
    runner: &FakeRunner,
    cache: &FakeCache,
) -> Vec<ToolRow> {
    let api = BrewApi {
        cache,
        path: Path::new(CACHE_PATH),
        bound: BOUND,
    };
    check_rows(rows, switch, runner, &api)
}

fn one(
    row: ToolRow,
    recorded: Recorded,
    switch: CheckSwitch,
    runner: &FakeRunner,
    cache: &FakeCache,
) -> ToolRow {
    let mut rows = many(vec![(row, recorded)], switch, runner, cache);
    assert_eq!(rows.len(), 1, "one row in, one row out");
    rows.remove(0)
}

fn brew_row(runner: &FakeRunner, cache: &FakeCache) -> ToolRow {
    one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        runner,
        cache,
    )
}

fn core_row(runner: &FakeRunner, cache: &FakeCache) -> ToolRow {
    one(
        installed_row("sideshow", "1.2.0"),
        CORE,
        CheckSwitch::On,
        runner,
        cache,
    )
}

fn mise_row(installed: &str, answer: Result<RunOutput, String>) -> (ToolRow, FakeRunner) {
    let runner = FakeRunner::mise_answering("codex", answer);
    let row = one(
        installed_row("codex", installed),
        CODEX,
        CheckSwitch::On,
        &runner,
        &FakeCache::fresh(),
    );
    (row, runner)
}

fn reason(verdict: &Verdict) -> &str {
    match verdict {
        Verdict::Unknown(why) => why,
        other => panic!("expected an unknown verdict, got {other:?}"),
    }
}

// brew: the answer counts only while brew's API cache is fresh.

#[test]
fn a_brew_tool_listed_while_the_api_cache_is_fresh_reads_behind_with_the_update_command() {
    let runner = FakeRunner::brew_printing(BREW_SIDESHOW_OUTDATED);
    let row = brew_row(&runner, &FakeCache::fresh());
    assert_eq!(row.verdict, Verdict::Behind);
    assert_eq!(row.current, Reading::Known("1.3.0".to_string()));
    let hint = row
        .hint
        .expect("a behind row shows the owning installer's command");
    assert_eq!(hint.kind, HintKind::Update);
    assert_eq!(
        hint.command,
        command_text(Installer::Brew, HintKind::Update, SIDESHOW.package)
    );
    assert!(
        !hint.source.is_empty(),
        "the hint names the source it comes from"
    );
}

#[test]
fn a_brew_tool_not_listed_while_the_api_cache_is_fresh_reads_current_with_no_command() {
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = core_row(&runner, &FakeCache::fresh());
    assert_eq!(row.verdict, Verdict::Current);
    assert_eq!(row.current, Reading::Known("1.2.0".to_string()));
    assert!(row.hint.is_none(), "a current tool needs no command");
}

#[test]
fn a_cache_one_second_under_the_bound_is_fresh() {
    // Homebrew treats a file as fresh while `Time.now - stale_seconds < mtime`, so an age
    // under the bound is fresh (Library/Homebrew/api.rb, `skip_download?`).
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let cache = FakeCache::aged(BOUND - Duration::from_secs(1));
    let row = core_row(&runner, &cache);
    assert_eq!(row.verdict, Verdict::Current);
    assert_eq!(row.current, Reading::Known("1.2.0".to_string()));
}

#[test]
fn a_brew_tool_not_listed_while_the_api_cache_is_stale_reads_unknown_never_current() {
    // An age equal to the bound is stale, as in Homebrew's own strict comparison.
    for age in [BOUND, BOUND * 100] {
        let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
        let row = brew_row(&runner, &FakeCache::aged(age));
        assert!(
            matches!(row.verdict, Verdict::Unknown(_)),
            "a cache of age {age:?} is stale, so brew's empty list proves nothing; got {:?}",
            row.verdict
        );
        assert!(
            matches!(row.current, Reading::Unknown(_)),
            "{:?}",
            row.current
        );
        assert!(row.hint.is_none());
    }
}

#[test]
fn a_stale_cache_reason_says_the_data_is_stale() {
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = brew_row(&runner, &FakeCache::aged(BOUND * 2));
    let why = reason(&row.verdict).to_lowercase();
    assert!(why.contains("stale"), "the reason names the cache: {why}");
}

#[test]
fn a_missing_or_unreadable_api_cache_reads_unknown_with_the_cause_never_current() {
    for cause in ["No such file or directory", "Permission denied"] {
        let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
        let row = brew_row(&runner, &FakeCache::unreadable(cause));
        let why = reason(&row.verdict);
        assert!(why.contains(cause), "the reason carries the cause: {why}");
        assert!(matches!(row.current, Reading::Unknown(_)));
        assert!(
            row.error.is_none(),
            "an unreadable cache is unknown, not an error row"
        );
    }
}

#[test]
fn the_brew_cache_is_read_once_at_the_path_the_check_was_given() {
    let runner = FakeRunner::brew_printing(BREW_SIDESHOW_OUTDATED);
    let cache = FakeCache::fresh();
    let rows = many(
        vec![
            (installed_row("sideshow", "1.2.0"), SIDESHOW),
            (installed_row("kos", "0.9.0"), KOS),
        ],
        CheckSwitch::On,
        &runner,
        &cache,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(cache.asked(), vec![CACHE_PATH.to_string()]);
    assert_eq!(
        runner.argvs(),
        vec![BREW_ARGV.map(String::from).to_vec()],
        "brew is asked once, not once per row"
    );
    assert_eq!(rows[0].verdict, Verdict::Behind);
    assert!(
        matches!(rows[1].verdict, Verdict::Unknown(_)),
        "a tap formula brew does not list proves nothing: {:?}",
        rows[1].verdict
    );
}

#[test]
fn a_tap_formula_is_matched_by_its_full_name_as_brew_prints_it() {
    // Recorded fixture: brew prints a tap formula as `<user>/<tap>/<name>`.
    let runner = FakeRunner::brew_printing(BREW_SIDESHOW_OUTDATED);
    let row = brew_row(&runner, &FakeCache::fresh());
    assert_eq!(row.verdict, Verdict::Behind);
    // The same short name under another tap is another formula, and an unlisted tap
    // formula reads unknown: brew's API cache does not cover taps.
    let runner = FakeRunner::brew_printing(BREW_OTHER_TAP_OUTDATED);
    let row = brew_row(&runner, &FakeCache::fresh());
    assert!(
        matches!(row.verdict, Verdict::Unknown(_)),
        "{:?}",
        row.verdict
    );
    assert!(matches!(row.current, Reading::Unknown(_)));
}

#[test]
fn a_brew_installer_that_cannot_be_run_reads_unknown_with_the_cause_never_current() {
    let runner = FakeRunner::new(Err("brew: command not found".to_string()), Vec::new());
    let row = brew_row(&runner, &FakeCache::fresh());
    assert!(
        reason(&row.verdict).contains("brew: command not found"),
        "the reason carries the cause: {:?}",
        row.verdict
    );
    assert!(matches!(row.current, Reading::Unknown(_)));
    assert!(
        row.error.is_none(),
        "out of reach is unknown, not an error row"
    );
}

#[test]
fn a_brew_command_that_exits_nonzero_is_an_error_row_naming_the_command_and_status() {
    let runner = FakeRunner::new(exited(1, ""), Vec::new());
    let row = brew_row(&runner, &FakeCache::fresh());
    assert_eq!(
        row.verdict,
        Verdict::Error,
        "a failed command is never current"
    );
    let error = row.error.expect("an error row says what failed");
    assert!(
        error.contains("brew outdated --json=v2"),
        "names the command: {error}"
    );
    assert!(
        error.contains("exit status 1"),
        "names the exit status: {error}"
    );
}

#[test]
fn brew_output_that_is_not_json_is_an_error_row_naming_the_command_never_current() {
    let runner = FakeRunner::brew_printing("Error: something went wrong");
    let row = brew_row(&runner, &FakeCache::fresh());
    assert_eq!(row.verdict, Verdict::Error);
    let error = row.error.expect("an error row says what failed");
    assert!(
        error.contains("brew outdated --json=v2"),
        "names the command: {error}"
    );
}

#[test]
fn brew_json_without_a_formulae_list_is_an_error_row_never_current() {
    let runner = FakeRunner::brew_printing("{}");
    let row = brew_row(&runner, &FakeCache::fresh());
    assert_eq!(
        row.verdict,
        Verdict::Error,
        "an answer that is not the v2 shape proves nothing"
    );
    assert!(row.error.is_some());
}

// mise: one `mise latest <tool>` per tool; a printed version is the positive sign.

#[test]
fn a_mise_tool_whose_latest_is_newer_reads_behind_with_the_update_command() {
    let (row, _) = mise_row("0.5.0", printed("0.6.0\n"));
    assert_eq!(row.verdict, Verdict::Behind);
    assert_eq!(row.current, Reading::Known("0.6.0".to_string()));
    let hint = row
        .hint
        .expect("a behind row shows the owning installer's command");
    assert_eq!(hint.kind, HintKind::Update);
    assert_eq!(
        hint.command,
        command_text(Installer::Mise, HintKind::Update, CODEX.package)
    );
}

#[test]
fn versions_are_compared_by_number_not_by_text() {
    let (row, _) = mise_row("1.2.0", printed("1.10.0\n"));
    assert_eq!(row.verdict, Verdict::Behind, "1.10.0 is newer than 1.2.0");
}

#[test]
fn a_mise_tool_whose_latest_equals_the_installed_version_reads_current_with_no_command() {
    let (row, _) = mise_row("0.6.0", printed("0.6.0\n"));
    assert_eq!(row.verdict, Verdict::Current);
    assert_eq!(row.current, Reading::Known("0.6.0".to_string()));
    assert!(row.hint.is_none(), "a current tool needs no command");
}

#[test]
fn a_mise_latest_that_exits_nonzero_reads_unknown_never_current() {
    // Ruling 01M98X7109: a nonzero exit reads unknown. mise prints the failure on stderr
    // and nothing on stdout; the exit status alone is not a sign either way.
    let (row, _) = mise_row("0.5.0", exited(1, ""));
    let why = reason(&row.verdict);
    assert!(
        why.contains("mise latest codex"),
        "names the command: {why}"
    );
    assert!(
        why.contains("exit status 1"),
        "names the exit status: {why}"
    );
    assert!(matches!(row.current, Reading::Unknown(_)));
    assert!(row.error.is_none());
}

#[test]
fn a_mise_latest_that_prints_nothing_reads_unknown_never_current() {
    for stdout in ["", "\n", "  \n"] {
        let (row, _) = mise_row("0.5.0", printed(stdout));
        assert!(
            matches!(row.verdict, Verdict::Unknown(_)),
            "empty output {stdout:?} is no sign, got {:?}",
            row.verdict
        );
        assert!(matches!(row.current, Reading::Unknown(_)));
    }
}

#[test]
fn a_mise_latest_that_prints_something_that_is_not_a_version_reads_unknown_never_current() {
    for stdout in ["mise ERROR codex not found in mise tool registry", "latest"] {
        let (row, _) = mise_row("0.5.0", printed(stdout));
        assert!(
            matches!(row.verdict, Verdict::Unknown(_)),
            "{stdout:?} is not a version, got {:?}",
            row.verdict
        );
        assert!(matches!(row.current, Reading::Unknown(_)));
    }
}

#[test]
fn a_mise_that_cannot_be_run_reads_unknown_with_the_cause_never_current() {
    let (row, _) = mise_row("0.5.0", Err("mise: command not found".to_string()));
    assert!(
        reason(&row.verdict).contains("mise: command not found"),
        "the reason carries the cause: {:?}",
        row.verdict
    );
    assert!(row.error.is_none());
}

#[test]
fn each_mise_tool_is_asked_once_with_its_own_latest_query() {
    let runner = FakeRunner::new(
        printed(BREW_NOTHING_OUTDATED),
        vec![
            ("codex", printed("0.6.0\n")),
            ("github:steveyegge/beads", printed("1.1.2\n")),
        ],
    );
    let rows = many(
        vec![
            (installed_row("codex", "0.5.0"), CODEX),
            (installed_row("bd", "1.1.2"), BEADS),
        ],
        CheckSwitch::On,
        &runner,
        &FakeCache::fresh(),
    );
    let mut argvs = runner.argvs();
    argvs.sort();
    assert_eq!(
        argvs,
        vec![
            vec!["mise", "latest", "codex"],
            vec!["mise", "latest", "github:steveyegge/beads"],
        ],
        "one query per tool, and no brew run for mise-only rows"
    );
    assert_eq!(rows[0].verdict, Verdict::Behind);
    assert_eq!(rows[1].verdict, Verdict::Current);
}

#[test]
fn a_mise_row_never_reads_the_brew_cache_and_a_stale_brew_cache_does_not_touch_it() {
    let runner = FakeRunner::mise_answering("codex", printed("0.6.0\n"));
    let cache = FakeCache::aged(BOUND * 10);
    let row = one(
        installed_row("codex", "0.5.0"),
        CODEX,
        CheckSwitch::On,
        &runner,
        &cache,
    );
    assert!(cache.asked().is_empty(), "brew's cache is brew's sign only");
    assert_eq!(row.verdict, Verdict::Behind);
}

#[test]
fn a_stale_brew_cache_leaves_a_mise_tool_in_the_same_run_measured() {
    let runner = FakeRunner::new(
        printed(BREW_NOTHING_OUTDATED),
        vec![("codex", printed("0.5.0\n"))],
    );
    let rows = many(
        vec![
            (installed_row("sideshow", "1.2.0"), SIDESHOW),
            (installed_row("codex", "0.5.0"), CODEX),
        ],
        CheckSwitch::On,
        &runner,
        &FakeCache::aged(BOUND * 10),
    );
    assert!(
        matches!(rows[0].verdict, Verdict::Unknown(_)),
        "{:?}",
        rows[0].verdict
    );
    assert_eq!(rows[1].verdict, Verdict::Current);
}

// The query environment, asserted exactly.

#[test]
fn the_brew_query_carries_exactly_the_no_update_environment() {
    let expected: Vec<(&str, &str)> = vec![
        ("HOMEBREW_NO_AUTO_UPDATE", "1"),
        ("HOMEBREW_NO_INSTALL_CLEANUP", "1"),
        ("HOMEBREW_NO_ANALYTICS", "1"),
        ("HOMEBREW_NO_ENV_HINTS", "1"),
    ];
    assert_eq!(query_env(Installer::Brew), expected.as_slice());
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let _ = brew_row(&runner, &FakeCache::fresh());
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    let want: Vec<(String, String)> = expected
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    assert_eq!(calls[0].1, want, "the environment of the brew run");
}

#[test]
fn the_mise_query_carries_exactly_no_variables() {
    // mise asks its own network for the latest version, so it cannot run with
    // MISE_OFFLINE: offline, `mise latest` can answer from a cache and read as a sign
    // that it reached its source. This is where the story's "no-update switches set"
    // yields to ruling 01M98X7109: mise has no other switch to set.
    let empty: &[(&str, &str)] = &[];
    assert_eq!(query_env(Installer::Mise), empty);
    let (_, runner) = mise_row("0.5.0", printed("0.6.0\n"));
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0].1.is_empty(),
        "the environment of the mise run: {:?}",
        calls[0].1
    );
}

// The off switch, rows that need no answer, and the switch's own resolution.

#[test]
fn with_the_check_off_nothing_runs_and_the_tool_reads_unknown_never_current() {
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let cache = FakeCache::fresh();
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::Off,
        &runner,
        &cache,
    );
    assert!(
        runner.calls().is_empty(),
        "the off switch gates the run itself"
    );
    assert!(cache.asked().is_empty(), "and the cache read");
    assert!(
        reason(&row.verdict).contains("off"),
        "the reason says the check is off: {:?}",
        row.verdict
    );
    assert!(
        matches!(row.current, Reading::Unknown(_)),
        "{:?}",
        row.current
    );
    assert!(row.hint.is_none());
}

#[test]
fn an_installed_version_that_is_not_known_reads_unknown_never_current() {
    let mut brew = installed_row("sideshow", "1.2.0");
    brew.installed = Reading::Unknown("receipt unreadable".to_string());
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = one(
        brew,
        SIDESHOW,
        CheckSwitch::On,
        &runner,
        &FakeCache::fresh(),
    );
    assert!(
        matches!(row.verdict, Verdict::Unknown(_)),
        "nothing to compare with, got {:?}",
        row.verdict
    );
    let mut mise = installed_row("codex", "0.5.0");
    mise.installed = Reading::Unknown("receipt unreadable".to_string());
    let runner = FakeRunner::mise_answering("codex", printed("0.5.0\n"));
    let row = one(mise, CODEX, CheckSwitch::On, &runner, &FakeCache::fresh());
    assert!(
        matches!(row.verdict, Verdict::Unknown(_)),
        "nothing to compare with, got {:?}",
        row.verdict
    );
}

#[test]
fn missing_no_installer_and_error_rows_are_left_as_they_were_and_nothing_is_run() {
    let mut missing = installed_row("sideshow", "1.2.0");
    missing.state = InstallState::Missing;
    missing.installed = Reading::None;
    let mut none = installed_row("aq", "1.0.0");
    none.state = InstallState::NoInstaller;
    none.installed = Reading::Unknown("no installer recorded".to_string());
    none.verdict = Verdict::Unknown("no installer recorded".to_string());
    let mut broken = installed_row("kos", "0.9.0");
    broken.verdict = Verdict::Error;
    broken.error = Some("receipt is not JSON".to_string());

    let before = vec![missing.clone(), none.clone(), broken.clone()];
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let cache = FakeCache::fresh();
    let after = many(
        vec![(missing, SIDESHOW), (none, SIDESHOW), (broken, KOS)],
        CheckSwitch::On,
        &runner,
        &cache,
    );
    assert_eq!(after, before);
    assert!(
        runner.calls().is_empty(),
        "no row needs an answer, so nothing runs"
    );
    assert!(cache.asked().is_empty(), "and no cache is read");
}

#[test]
fn the_switch_is_on_when_neither_the_config_nor_the_environment_says_otherwise() {
    assert_eq!(resolve_switch(None, None), Ok(CheckSwitch::On));
}

#[test]
fn the_config_key_turns_the_check_off_and_on() {
    assert_eq!(resolve_switch(Some("off"), None), Ok(CheckSwitch::Off));
    assert_eq!(resolve_switch(Some("on"), None), Ok(CheckSwitch::On));
}

#[test]
fn the_environment_overrides_the_config_key_in_both_directions() {
    assert_eq!(
        resolve_switch(Some("on"), Some("off")),
        Ok(CheckSwitch::Off)
    );
    assert_eq!(resolve_switch(Some("off"), Some("on")), Ok(CheckSwitch::On));
}

#[test]
fn a_value_that_is_neither_on_nor_off_is_an_error_naming_the_value() {
    let err = resolve_switch(Some("sometimes"), None).expect_err("not a switch value");
    assert!(err.contains("sometimes"), "names the value: {err}");
    let err = resolve_switch(None, Some("0")).expect_err("not a switch value");
    assert!(err.contains('0'), "names the value: {err}");
}

#[test]
fn the_switch_has_a_named_config_key_and_environment_variable() {
    assert_eq!(BEHIND_CHECK_KEY, "tools.behind_check");
    assert_eq!(BEHIND_CHECK_ENV, "USHER_BEHIND_CHECK");
}

// The ruled brew source: the 86400 s bound and the cache path rule (director 01M98XQ9GY).

#[test]
fn the_standard_brew_source_uses_the_ruled_bound_of_86400_seconds() {
    // Pinned against the literal, so a bound of seven days or zero fails, and against the
    // exported constant, so the constant and the wiring cannot drift apart.
    let cache = FakeCache::fresh();
    let api = BrewApi::standard(&cache, Path::new(CACHE_PATH));
    assert_eq!(
        api.bound,
        Duration::from_secs(86_400),
        "the standard source carries the ruled bound"
    );
    assert_eq!(api.bound, BREW_API_BOUND);
    assert_eq!(BREW_API_BOUND, Duration::from_secs(86_400));
}

#[test]
fn the_standard_brew_source_reads_a_cache_just_under_the_bound_fresh_and_at_the_bound_stale() {
    // The behavior of the ruled bound, end to end: the age values are literals, not the
    // test's own BOUND, so the source must carry 86400 s itself.
    let path = Path::new(CACHE_PATH);
    let ages = [
        (86_399, Verdict::Current),
        (86_400, Verdict::Unknown(String::new())),
    ];
    for (secs, expected) in ages {
        let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
        let cache = FakeCache::aged(Duration::from_secs(secs));
        let api = BrewApi::standard(&cache, path);
        let rows = check_rows(
            vec![(installed_row("sideshow", "1.2.0"), CORE)],
            CheckSwitch::On,
            &runner,
            &api,
        );
        assert_eq!(rows.len(), 1);
        let ok = matches!(
            (&expected, &rows[0].verdict),
            (Verdict::Current, Verdict::Current) | (Verdict::Unknown(_), Verdict::Unknown(_))
        );
        assert!(
            ok,
            "a cache {secs} s old under the standard source: wanted {expected:?}, got {:?}",
            rows[0].verdict
        );
    }
}

#[test]
fn the_brew_api_cache_path_follows_the_accepted_rule() {
    assert_eq!(
        BREW_API_CACHE_TEMPLATE,
        "api/internal/packages.<tag>.jws.json"
    );
    assert_eq!(
        brew_api_cache_path(Path::new("/cache"), "arm64_tahoe"),
        Path::new("/cache/api/internal/packages.arm64_tahoe.jws.json"),
        "the file sits under the brew cache, named for the bottle tag"
    );
    assert_eq!(
        brew_api_cache_path(Path::new("/Users/p/Library/Caches/Homebrew"), "sonoma"),
        Path::new("/Users/p/Library/Caches/Homebrew/api/internal/packages.sonoma.jws.json")
    );
}

#[test]
fn a_stale_cache_that_lists_the_tool_as_outdated_reads_unknown_never_behind_or_current() {
    // epics.md:557: a stale cache reads unknown. The list is not trusted either way, so a
    // listed tool is not behind, and the stale list does not make any tool current.
    let runner = FakeRunner::brew_printing(BREW_SIDESHOW_OUTDATED);
    let row = brew_row(&runner, &FakeCache::aged(BOUND));
    match &row.verdict {
        Verdict::Unknown(why) => assert!(
            why.to_lowercase().contains("stale"),
            "the reason names the stale cache: {why}"
        ),
        other => panic!("a stale cache that lists the tool must read unknown, got {other:?}"),
    }
    assert!(
        matches!(row.current, Reading::Unknown(_)),
        "no current version is reported from a stale list: {:?}",
        row.current
    );
    assert!(
        row.hint.is_none(),
        "an unknown tool shows no update command"
    );
    assert!(row.error.is_none());
}

#[test]
fn a_brew_failure_is_an_error_row_whatever_the_cache_age() {
    // Director ruling 01M99BH4Q1Q47CF9GZFFZTPFR1: a brew run that exits nonzero, or
    // prints something that is not the v2 shape, is an error row at any cache age. The
    // freshness rule applies only after brew has succeeded.
    let stale = FakeCache::aged(BOUND * 10);
    let failures = [
        ("a nonzero exit", FakeRunner::new(exited(1, ""), Vec::new())),
        (
            "output that is not JSON",
            FakeRunner::brew_printing("Error: something went wrong"),
        ),
        (
            "JSON without a formulae list",
            FakeRunner::brew_printing("{}"),
        ),
    ];
    for (what, runner) in failures {
        let row = brew_row(&runner, &stale);
        assert_eq!(
            row.verdict,
            Verdict::Error,
            "{what} with a stale cache is an error row, not unknown; got {:?}",
            row.verdict
        );
        let error = row.error.expect("an error row says what failed");
        assert!(
            error.contains("brew outdated --json=v2"),
            "{what}: names the command: {error}"
        );
    }
}
