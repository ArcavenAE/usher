//! Story 2.1, part 2: the behind-check, under operator ruling I-1094.
//!
//! Usher runs `brew outdated --json` and `mise outdated --json`; the installer makes its
//! own network calls and usher sends nothing itself. A tool the installer lists as
//! outdated reads behind; one it does not list reads current. With the check off, or an
//! installer out of reach, a tool reads unknown and never current. An installer command
//! that fails is an error row naming the command and its exit status.
//!
//! The runner is a fake held in memory: no test starts a process or touches a network.

use std::cell::RefCell;

use usher_core::{
    BEHIND_CHECK_ENV, BEHIND_CHECK_KEY, CheckSwitch, HintKind, InstallState, Installer, Reading,
    Recorded, RunOutput, Runner, ToolRow, Verdict, check_rows, command_text, no_update_env,
    outdated_env, resolve_switch,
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
const CODEX: Recorded = Recorded {
    installer: Installer::Mise,
    package: "codex",
};

const BREW_ARGV: [&str; 3] = ["brew", "outdated", "--json"];
const MISE_ARGV: [&str; 3] = ["mise", "outdated", "--json"];

/// What `brew outdated --json` prints when sideshow is outdated.
const BREW_SIDESHOW_OUTDATED: &str = r#"{"formulae":[{"name":"arcavenae/tap/sideshow","installed_versions":["1.2.0"],"current_version":"1.3.0","pinned":false,"pinned_version":null}],"casks":[]}"#;

/// What `brew outdated --json` prints when nothing is outdated.
const BREW_NOTHING_OUTDATED: &str = r#"{"formulae":[],"casks":[]}"#;

/// What `mise outdated --json` prints when codex is outdated.
const MISE_CODEX_OUTDATED: &str = r#"{"codex":{"name":"codex","requested":"latest","current":"0.5.0","latest":"0.6.0","bump":"0.6.0"}}"#;

type Call = (Vec<String>, Vec<(String, String)>);

/// A runner that answers from fixed results and records every call.
struct FakeRunner {
    brew: Result<RunOutput, String>,
    mise: Result<RunOutput, String>,
    calls: RefCell<Vec<Call>>,
}

fn printed(stdout: &str) -> Result<RunOutput, String> {
    Ok(RunOutput {
        status: 0,
        stdout: stdout.to_string(),
    })
}

impl FakeRunner {
    fn new(brew: Result<RunOutput, String>, mise: Result<RunOutput, String>) -> Self {
        Self {
            brew,
            mise,
            calls: RefCell::new(Vec::new()),
        }
    }

    fn brew_printing(stdout: &str) -> Self {
        Self::new(printed(stdout), printed("{}"))
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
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
        match argv.first().copied() {
            Some("brew") => self.brew.clone(),
            Some("mise") => self.mise.clone(),
            other => panic!("the check ran an unexpected command: {other:?}"),
        }
    }
}

fn installed_row(name: &str, version: &str) -> ToolRow {
    ToolRow {
        name: name.to_string(),
        state: InstallState::Installed,
        source: "brew (arcavenae/tap)".to_string(),
        installed: Reading::Known(version.to_string()),
        current: Reading::Unknown(NOT_RUN.to_string()),
        verdict: Verdict::Unknown(NOT_RUN.to_string()),
        error: None,
        hint: None,
    }
}

fn one(row: ToolRow, recorded: Recorded, switch: CheckSwitch, runner: &FakeRunner) -> ToolRow {
    let mut rows = check_rows(vec![(row, recorded)], switch, runner);
    assert_eq!(rows.len(), 1, "one row in, one row out");
    rows.remove(0)
}

#[test]
fn a_brew_tool_the_installer_lists_as_outdated_reads_behind_with_the_update_command() {
    let runner = FakeRunner::brew_printing(BREW_SIDESHOW_OUTDATED);
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        &runner,
    );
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
fn a_mise_tool_the_installer_lists_as_outdated_reads_behind_with_the_update_command() {
    let runner = FakeRunner::new(printed("{}"), printed(MISE_CODEX_OUTDATED));
    let row = one(
        installed_row("codex", "0.5.0"),
        CODEX,
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(row.verdict, Verdict::Behind);
    assert_eq!(row.current, Reading::Known("0.6.0".to_string()));
    let hint = row
        .hint
        .expect("a behind row shows the owning installer's command");
    assert_eq!(
        hint.command,
        command_text(Installer::Mise, HintKind::Update, CODEX.package)
    );
}

#[test]
fn a_tool_the_installer_does_not_list_reads_current_with_no_command() {
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(row.verdict, Verdict::Current);
    assert_eq!(row.current, Reading::Known("1.2.0".to_string()));
    assert!(row.hint.is_none(), "a current tool needs no command");
}

#[test]
fn each_installer_is_asked_once_with_exactly_the_two_ruled_commands() {
    let runner = FakeRunner::new(
        printed(BREW_SIDESHOW_OUTDATED),
        printed(MISE_CODEX_OUTDATED),
    );
    let rows = check_rows(
        vec![
            (installed_row("sideshow", "1.2.0"), SIDESHOW),
            (installed_row("kos", "0.9.0"), KOS),
            (installed_row("codex", "0.5.0"), CODEX),
        ],
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(rows.len(), 3);
    let argvs: Vec<Vec<String>> = runner.calls().into_iter().map(|(argv, _)| argv).collect();
    assert_eq!(
        argvs.len(),
        2,
        "one run per installer, not one per row: {argvs:?}"
    );
    assert!(
        argvs.contains(&BREW_ARGV.map(String::from).to_vec()),
        "{argvs:?}"
    );
    assert!(
        argvs.contains(&MISE_ARGV.map(String::from).to_vec()),
        "{argvs:?}"
    );
    assert_eq!(rows[0].verdict, Verdict::Behind);
    assert_eq!(
        rows[1].verdict,
        Verdict::Current,
        "kos is not in brew's outdated list"
    );
    assert_eq!(rows[2].verdict, Verdict::Behind);
}

#[test]
fn each_query_carries_the_environment_the_outdated_table_names() {
    let runner = FakeRunner::new(printed(BREW_NOTHING_OUTDATED), printed("{}"));
    let _ = check_rows(
        vec![
            (installed_row("sideshow", "1.2.0"), SIDESHOW),
            (installed_row("codex", "0.5.0"), CODEX),
        ],
        CheckSwitch::On,
        &runner,
    );
    let calls = runner.calls();
    assert_eq!(calls.len(), 2, "both installers are asked");
    for (argv, env) in calls {
        let installer = if argv[0] == "brew" {
            Installer::Brew
        } else {
            Installer::Mise
        };
        let want: Vec<(String, String)> = outdated_env(installer)
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        assert_eq!(env, want, "the environment of `{}`", argv.join(" "));
    }
}

#[test]
fn the_brew_query_keeps_the_no_update_environment_and_the_mise_query_is_not_offline() {
    assert_eq!(
        outdated_env(Installer::Brew),
        no_update_env(Installer::Brew),
        "brew must not update, clean up or send analytics on a query"
    );
    assert!(
        outdated_env(Installer::Mise)
            .iter()
            .all(|(name, _)| *name != "MISE_OFFLINE"),
        "mise asks its own network for the latest version, so it cannot run offline"
    );
}

#[test]
fn with_the_check_off_no_installer_runs_and_the_tool_reads_unknown_never_current() {
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::Off,
        &runner,
    );
    assert!(
        runner.calls().is_empty(),
        "the off switch gates the run itself"
    );
    match &row.verdict {
        Verdict::Unknown(why) => {
            assert!(
                why.contains("off"),
                "the reason says the check is off: {why}"
            );
        }
        other => panic!("an off check must read unknown, got {other:?}"),
    }
    assert!(
        matches!(row.current, Reading::Unknown(_)),
        "{:?}",
        row.current
    );
    assert!(row.hint.is_none());
}

#[test]
fn an_installer_that_cannot_be_run_reads_unknown_with_the_cause_never_current() {
    let runner = FakeRunner::new(Err("brew: command not found".to_string()), printed("{}"));
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        &runner,
    );
    match &row.verdict {
        Verdict::Unknown(why) => assert!(
            why.contains("brew: command not found"),
            "the reason carries the cause: {why}"
        ),
        other => panic!("an installer out of reach must read unknown, got {other:?}"),
    }
    assert!(matches!(row.current, Reading::Unknown(_)));
    assert!(
        row.error.is_none(),
        "out of reach is unknown, not an error row"
    );
}

#[test]
fn an_installer_command_that_exits_nonzero_is_an_error_row_naming_the_command_and_status() {
    let runner = FakeRunner::new(
        Ok(RunOutput {
            status: 1,
            stdout: String::new(),
        }),
        printed("{}"),
    );
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(
        row.verdict,
        Verdict::Error,
        "a failed command is never current"
    );
    let error = row.error.expect("an error row says what failed");
    assert!(
        error.contains("brew outdated --json"),
        "names the command: {error}"
    );
    assert!(
        error.contains("exit status 1"),
        "names the exit status: {error}"
    );
}

#[test]
fn output_that_is_not_json_is_an_error_row_naming_the_command_never_current() {
    let runner = FakeRunner::brew_printing("Error: something went wrong");
    let row = one(
        installed_row("sideshow", "1.2.0"),
        SIDESHOW,
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(row.verdict, Verdict::Error);
    let error = row.error.expect("an error row says what failed");
    assert!(
        error.contains("brew outdated --json"),
        "names the command: {error}"
    );
}

#[test]
fn an_installed_version_that_is_not_known_reads_unknown_never_current() {
    let mut row = installed_row("sideshow", "1.2.0");
    row.installed = Reading::Unknown("receipt unreadable".to_string());
    let runner = FakeRunner::brew_printing(BREW_NOTHING_OUTDATED);
    let row = one(row, SIDESHOW, CheckSwitch::On, &runner);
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
    let after = check_rows(
        vec![(missing, SIDESHOW), (none, SIDESHOW), (broken, KOS)],
        CheckSwitch::On,
        &runner,
    );
    assert_eq!(after, before);
    assert!(
        runner.calls().is_empty(),
        "no row needs an answer, so nothing runs"
    );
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
