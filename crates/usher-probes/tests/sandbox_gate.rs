//! A test that needs `sandbox-exec` skips only where the sandbox cannot nest,
//! and never in CI.

mod common;

use common::{Gate, apply, gate};

/// What `sandbox-exec` prints, with exit 71, inside another sandbox.
const REFUSED: &str = "sandbox-exec: sandbox_apply: Operation not permitted\n";

#[test]
fn the_exact_nested_refusal_skips_and_the_skip_line_names_the_reason() {
    assert_eq!(gate(Some(71), REFUSED, false), Gate::Skip);

    let mut out = Vec::new();
    assert!(
        apply(&Gate::Skip, "demo_test", &mut out),
        "a skip must return early from the test"
    );
    let line = String::from_utf8(out).expect("text");
    assert!(
        line.starts_with("SKIP demo_test: ")
            && line.contains("sandbox_apply: Operation not permitted"),
        "the skip line names the test and the reason: {line:?}"
    );
}

#[test]
fn any_other_result_of_the_trivial_call_does_not_skip() {
    let others: [(Option<i32>, &str); 7] = [
        (
            Some(71),
            "a first line\nsandbox-exec: sandbox_apply: Operation not permitted\n",
        ),
        (Some(0), ""),
        (Some(71), ""),
        (
            Some(71),
            "sandbox-exec: execvp() of '/usr/bin/true' failed: Operation not permitted\n",
        ),
        (Some(1), REFUSED),
        (None, REFUSED),
        (
            Some(71),
            "sandbox-exec: sandbox_apply: Operation not permitted\nand a second line\n",
        ),
    ];
    for (code, stderr) in others {
        for ci in [false, true] {
            assert_eq!(
                gate(code, stderr, ci),
                Gate::Run,
                "{code:?} {stderr:?} ci={ci}"
            );
        }
    }

    let mut out = Vec::new();
    assert!(
        !apply(&Gate::Run, "demo_test", &mut out),
        "a test that runs must not return early"
    );
    assert!(out.is_empty(), "a test that runs prints no skip line");
}

#[test]
fn the_exact_refusal_in_ci_is_a_failure_and_not_a_skip() {
    assert_eq!(gate(Some(71), REFUSED, true), Gate::FailInCi);

    let caught = std::panic::catch_unwind(|| apply(&Gate::FailInCi, "demo_test", &mut Vec::new()));
    assert!(caught.is_err(), "a skip in CI must fail the test");
}
