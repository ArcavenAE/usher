//! Story 2.1, part 2: the behind-check. A row learns its source's current version and
//! reads behind, current or unknown. With the check off, or the source out of reach, a
//! tool reads unknown and never current. A source command that fails is an error row that
//! names the command and its exit status.

use std::cell::Cell;

use usher_core::{
    ALL, CheckSwitch, Class, CurrentSource, HintKind, InstallState, Installer, Method, Place,
    Reading, Recorded, SourceError, ToolRow, Verdict, check_row, command_text, descriptor,
};

const NOT_RUN: &str = "version check not run";

const BREW_TOOL: Recorded = Recorded {
    installer: Installer::Brew,
    package: "arcavenae/tap/sideshow",
};

/// A source that answers from a fixed result and counts how often it is asked.
struct FixedSource {
    answer: Result<String, SourceError>,
    asked: Cell<usize>,
}

impl FixedSource {
    fn answering(version: &str) -> Self {
        Self {
            answer: Ok(version.to_string()),
            asked: Cell::new(0),
        }
    }

    fn failing(error: SourceError) -> Self {
        Self {
            answer: Err(error),
            asked: Cell::new(0),
        }
    }
}

impl CurrentSource for FixedSource {
    fn current_version(&self, _recorded: Recorded) -> Result<String, SourceError> {
        self.asked.set(self.asked.get() + 1);
        self.answer.clone()
    }
}

fn installed_row(version: &str) -> ToolRow {
    ToolRow {
        name: "sideshow".to_string(),
        state: InstallState::Installed,
        source: "brew (arcavenae/tap)".to_string(),
        installed: Reading::Known(version.to_string()),
        current: Reading::Unknown(NOT_RUN.to_string()),
        verdict: Verdict::Unknown(NOT_RUN.to_string()),
        error: None,
        hint: None,
    }
}

fn check(row: ToolRow, switch: CheckSwitch, source: &FixedSource) -> ToolRow {
    check_row(row, BREW_TOOL, switch, source)
}

#[test]
fn an_installed_version_older_than_the_sources_reads_behind_with_the_update_command() {
    let source = FixedSource::answering("1.3.0");
    let row = check(installed_row("1.2.0"), CheckSwitch::On, &source);
    assert_eq!(row.verdict, Verdict::Behind, "1.2.0 is behind 1.3.0");
    assert_eq!(row.current, Reading::Known("1.3.0".to_string()));
    let hint = row
        .hint
        .expect("a behind row shows the owning installer's command");
    assert_eq!(hint.kind, HintKind::Update);
    assert_eq!(
        hint.command,
        command_text(Installer::Brew, HintKind::Update, BREW_TOOL.package)
    );
    assert!(
        !hint.source.is_empty(),
        "the hint names the source it comes from"
    );
    assert_eq!(source.asked.get(), 1, "one question per row");
}

#[test]
fn versions_are_compared_as_numbers_not_as_text() {
    let source = FixedSource::answering("1.10.0");
    let row = check(installed_row("1.9.0"), CheckSwitch::On, &source);
    assert_eq!(row.verdict, Verdict::Behind, "1.9.0 is behind 1.10.0");
}

#[test]
fn an_installed_version_equal_to_the_sources_reads_current_with_no_command() {
    let source = FixedSource::answering("1.3.0");
    let row = check(installed_row("1.3.0"), CheckSwitch::On, &source);
    assert_eq!(row.verdict, Verdict::Current);
    assert_eq!(row.current, Reading::Known("1.3.0".to_string()));
    assert!(row.hint.is_none(), "a current tool needs no command");
}

#[test]
fn an_installed_version_newer_than_the_sources_is_not_behind() {
    let source = FixedSource::answering("1.3.0");
    let row = check(installed_row("1.4.0"), CheckSwitch::On, &source);
    assert_ne!(row.verdict, Verdict::Behind, "a newer copy is not behind");
    assert_eq!(row.current, Reading::Known("1.3.0".to_string()));
    assert!(row.hint.is_none());
}

#[test]
fn with_the_check_off_no_source_is_asked_and_the_tool_reads_unknown_never_current() {
    let source = FixedSource::answering("1.3.0");
    let row = check(installed_row("1.3.0"), CheckSwitch::Off, &source);
    assert_eq!(
        source.asked.get(),
        0,
        "the off switch gates the call itself"
    );
    match &row.verdict {
        Verdict::Unknown(why) => assert!(
            why.contains("off"),
            "the reason says the check is off: {why}"
        ),
        other => panic!("an off check must read unknown, got {other:?}"),
    }
    assert!(
        matches!(row.current, Reading::Unknown(_)),
        "the source's version is not known with the check off: {:?}",
        row.current
    );
    assert!(row.hint.is_none());
}

#[test]
fn a_source_out_of_reach_reads_unknown_with_the_reason_never_current() {
    let source = FixedSource::failing(SourceError::Unreachable("no route to host".to_string()));
    let row = check(installed_row("1.3.0"), CheckSwitch::On, &source);
    match &row.verdict {
        Verdict::Unknown(why) => assert!(
            why.contains("no route to host"),
            "the reason carries the cause: {why}"
        ),
        other => panic!("an unreachable source must read unknown, got {other:?}"),
    }
    assert!(matches!(row.current, Reading::Unknown(_)));
    assert!(
        row.error.is_none(),
        "an unreachable network is unknown, not an error row"
    );
}

#[test]
fn a_source_command_that_fails_is_an_error_row_naming_the_command_and_its_status() {
    let source = FixedSource::failing(SourceError::CommandFailed {
        command: "brew info --json=v2 sideshow".to_string(),
        status: 1,
    });
    let row = check(installed_row("1.3.0"), CheckSwitch::On, &source);
    assert_eq!(
        row.verdict,
        Verdict::Error,
        "a failed command is never current"
    );
    let error = row.error.expect("an error row says what failed");
    assert!(
        error.contains("brew info --json=v2 sideshow"),
        "names the command: {error}"
    );
    assert!(
        error.contains("exit status 1"),
        "names the exit status: {error}"
    );
}

#[test]
fn a_source_that_answers_with_no_version_reads_unknown_never_current() {
    let source = FixedSource::answering("");
    let row = check(installed_row("1.3.0"), CheckSwitch::On, &source);
    assert!(
        matches!(row.verdict, Verdict::Unknown(_)),
        "an empty answer is unknown, got {:?}",
        row.verdict
    );
}

#[test]
fn an_installed_version_that_is_not_known_reads_unknown_never_current() {
    let mut row = installed_row("1.3.0");
    row.installed = Reading::Unknown("receipt unreadable".to_string());
    let source = FixedSource::answering("1.3.0");
    let row = check(row, CheckSwitch::On, &source);
    assert!(
        matches!(row.verdict, Verdict::Unknown(_)),
        "nothing to compare with, got {:?}",
        row.verdict
    );
}

#[test]
fn a_missing_tool_is_left_as_it_was_and_no_source_is_asked() {
    let mut row = installed_row("1.3.0");
    row.state = InstallState::Missing;
    row.installed = Reading::None;
    let before = row.clone();
    let source = FixedSource::answering("1.3.0");
    let after = check(row, CheckSwitch::On, &source);
    assert_eq!(after, before);
    assert_eq!(source.asked.get(), 0);
}

#[test]
fn a_tool_with_no_recorded_installer_is_left_as_it_was_and_no_source_is_asked() {
    let mut row = installed_row("1.3.0");
    row.state = InstallState::NoInstaller;
    row.installed = Reading::Unknown("no installer recorded".to_string());
    row.verdict = Verdict::Unknown("no installer recorded".to_string());
    let before = row.clone();
    let source = FixedSource::answering("1.3.0");
    let after = check(row, CheckSwitch::On, &source);
    assert_eq!(after, before);
    assert_eq!(source.asked.get(), 0);
}

#[test]
fn a_row_that_is_already_an_error_is_left_as_it_was_and_no_source_is_asked() {
    let mut row = installed_row("1.3.0");
    row.verdict = Verdict::Error;
    row.error = Some("receipt is not JSON".to_string());
    let before = row.clone();
    let source = FixedSource::answering("1.3.0");
    let after = check(row, CheckSwitch::On, &source);
    assert_eq!(after, before);
    assert_eq!(source.asked.get(), 0);
}

#[test]
fn the_registry_lists_a_version_check_call_for_each_installer_the_story_reads() {
    let checks = ALL
        .iter()
        .map(|egress| descriptor(*egress))
        .filter(|d| d.class == Class::VersionCheck)
        .count();
    assert!(
        checks >= 2,
        "brew and mise each need a registered version-check call, found {checks}"
    );
}

#[test]
fn a_version_check_call_sends_only_the_program_name_and_the_package_it_asks_about() {
    let mut checked = 0;
    for egress in ALL {
        let d = descriptor(*egress);
        if d.class != Class::VersionCheck {
            continue;
        }
        checked += 1;
        assert_eq!(
            d.method,
            Method::Get,
            "`{}` reads, it does not send a body",
            d.name
        );
        for field in d.fields {
            assert_ne!(
                field.place,
                Place::Body,
                "`{}` field `{}` travels in a body",
                d.name,
                field.name
            );
            assert!(
                matches!(field.name, "user-agent" | "package"),
                "`{}` sends `{}`; a version check may send only the program name and the package",
                d.name,
                field.name
            );
        }
    }
    assert!(
        checked > 0,
        "no version-check call is registered, so nothing was checked"
    );
}
