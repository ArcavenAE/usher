//! A maintainer's run of the untrusted-project skills probe against the real `codex` on
//! `PATH`. It lives in `tests/` for the same reason as `claude_defaults_real.rs`.

use usher_probes::{fragment::Date, probes::codex_project_skills::probe};
use usher_testkit::ScratchHome;

/// Prints the fragment and panics with `not run: <reason>` when the probe
/// cannot measure. Run with
/// `cargo test -p usher-probes --test codex_project_skills_real -- --ignored --nocapture`.
#[test]
#[ignore = "starts the real codex; run by a maintainer against a new release"]
fn codex_project_skills_load_when_untrusted_against_the_real_codex() {
    let scratch = ScratchHome::new().expect("scratch home");
    let today = Date::from_unix_secs(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    match probe(&scratch, today, None) {
        Ok(fragment) => {
            println!(
                "probe codex-project-skills-untrusted: {}",
                fragment.render()
            );
            assert!(
                fragment.render().contains("outcome = \"passed\""),
                "the claim did not hold: {}",
                fragment.render()
            );
        }
        Err(not_run) => panic!("{not_run}"),
    }
}
