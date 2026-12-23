//! A maintainer's run of the `"$defaults"` probe against the real `claude` on
//! `PATH`. It lives in `tests/` and not in `src/probes/` because the
//! process-start scan reads all of `src`, test modules included, and this test
//! must build a scratch home. Placement allows this one class: an ignored test
//! that needs a real external binary, in a file directly under `tests/` whose
//! name ends in `_real.rs`.

use usher_probes::{fragment::Date, probes::claude_defaults::probe};
use usher_testkit::ScratchHome;

/// Prints the fragment and panics with `not run: <reason>` when the probe
/// cannot measure. Run with
/// `cargo test -p usher-probes --test claude_defaults_real -- --ignored`.
#[test]
#[ignore = "starts the real claude; run by a maintainer against a new release"]
fn claude_defaults_omitted_against_the_real_claude() {
    let scratch = ScratchHome::new().expect("scratch home");
    let today = Date::from_unix_secs(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    match probe(&scratch, today, None) {
        Ok(fragment) => {
            println!("probe claude-defaults-omitted: {}", fragment.render());
            assert!(
                fragment.render().contains("outcome = \"passed\""),
                "the claim did not hold: {}",
                fragment.render()
            );
        }
        Err(not_run) => panic!("{not_run}"),
    }
}
