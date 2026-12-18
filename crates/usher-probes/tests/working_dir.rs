//! A spec may name the directory a launched process runs in. Without one the
//! process keeps the caller's directory, and a missing directory is a failed
//! start, not a silent fall back.

mod common;

use std::{fs, path::PathBuf};

use common::{fake_harness, hold};
use usher_probes::{
    fragment::{Date, Network},
    run::{Spec, Unmeasured, run_with_host_state},
};
use usher_testkit::ScratchHome;

fn today() -> Date {
    Date::new(2026, 11, 20).expect("a real date")
}

/// What `pwd -P` prints for a process the launcher starts under `spec`.
fn launched_cwd(spec: &Spec<'_>, scratch: &ScratchHome) -> Result<PathBuf, String> {
    let seen = std::cell::RefCell::new(None);
    run_with_host_state(
        Network::NotDenied,
        spec,
        scratch,
        today(),
        |_, _| Ok(()),
        |_, launcher| {
            let output = launcher
                .run("/bin/pwd", &["-P"])
                .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            *seen.borrow_mut() = Some(PathBuf::from(
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
            ));
            Ok(true)
        },
    )
    .map_err(|err| err.to_string())?;
    Ok(seen.into_inner().expect("the claim ran"))
}

#[test]
fn a_started_process_runs_in_the_spec_working_dir() {
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = fake_harness(&scratch, "fakeh", "fakeh 1.2.3");
    let dir = scratch.root().join("proj");
    fs::create_dir_all(&dir).expect("project dir");

    let plain = Spec::new("demo-probe", "fakeh").search_path(bin.as_os_str());
    let inherited = launched_cwd(&plain, &scratch).expect("a start without a working dir");
    assert_eq!(
        inherited,
        std::env::current_dir()
            .and_then(fs::canonicalize)
            .expect("cwd"),
        "control: with no working dir the process keeps the caller's directory"
    );

    let spec = plain.working_dir(&dir);
    assert_eq!(
        launched_cwd(&spec, &scratch).expect("a start in the working dir"),
        fs::canonicalize(&dir).expect("canonical project dir")
    );
}

#[test]
fn a_missing_working_dir_fails_the_first_start_and_is_not_created() {
    let scratch = ScratchHome::new().expect("scratch home");
    let bin = fake_harness(&scratch, "fakeh", "fakeh 1.2.3");
    let missing = scratch.root().join("not-yet-made");
    let spec = Spec::new("demo-probe", "fakeh")
        .search_path(bin.as_os_str())
        .working_dir(&missing);
    // The version query is the first start; a missing directory fails it.
    let not_run = run_with_host_state(
        Network::NotDenied,
        &spec,
        &scratch,
        today(),
        |_, _| Ok(()),
        hold,
    )
    .expect_err("a start in a directory that does not exist is not a result");
    assert!(
        not_run.to_string().contains("did not run"),
        "the failure names the start that failed: {not_run}"
    );
    assert!(
        !missing.exists(),
        "the launcher does not create the directory"
    );
}
