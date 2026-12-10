//! Probe: codex loads project skills from `.codex/skills` and `.agents/skills`
//! of a project it has been told not to trust, while the same project's own
//! `.codex/config.toml` is not applied.
//!
//! The probe builds a project under the scratch root with a project skill in
//! each folder and a project config that carries a marker, and a user-level
//! skill in the scratch codex home. The control marks the project trusted and
//! reads `codex debug prompt-input`: it needs the user skill and the project
//! config marker on stdout, which shows the instrument lists skills and
//! applies a trusted project's config. The claim rewrites the entry to an
//! explicit `trust_level = "untrusted"` and reads it again: it holds when both
//! project skills are listed and the project config marker is not. The entry is
//! keyed by the project's canonical path, which is the key codex matches.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use usher_testkit::ScratchHome;

use crate::{
    fragment::{Date, Fragment, Network},
    network::host_state,
    run::{Harness, HarnessKind, Launcher, NotRun, Spec, Unmeasured, run_with_host_state},
};

const USER_MARKER: &str = "CTL-7731";
const CODEX_SKILL_MARKER: &str = "PROJ-5521";
const AGENTS_SKILL_MARKER: &str = "AGENT-9913";
const CONFIG_MARKER: &str = "PROJCFG-MARK-4410";

/// Runs the probe under `scratch`, looking for `codex` on `search_path`
/// (or `PATH` when `None`), on the host's own network state.
pub fn probe(
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    probe_on(host_state(), scratch, today, search_path)
}

/// As [`probe`], on a host taken to deny the network or not.
pub fn probe_on(
    host: Network,
    scratch: &ScratchHome,
    today: Date,
    search_path: Option<&OsStr>,
) -> Result<Fragment, NotRun> {
    // The first start runs in the project, so the directory exists before it.
    // When it cannot be made, that start fails and the probe is not run.
    let project = scratch.root().join("proj");
    let _ = fs::create_dir_all(&project);
    let project = fs::canonicalize(&project).unwrap_or(project);
    let mut spec = Spec::new("codex-project-skills-untrusted", "codex")
        .harness(HarnessKind::Codex)
        .working_dir(&project);
    if let Some(path) = search_path {
        spec = spec.search_path(path);
    }
    run_with_host_state(
        host,
        &spec,
        scratch,
        today,
        |harness, launcher| {
            write_fixtures(launcher, &project)
                .and_then(|()| write_trust(launcher, &project, "trusted"))
                .map_err(|err| format!("the fixtures were not written: {err}"))?;
            let seen = prompt_input(harness, launcher)?;
            if !seen.contains(USER_MARKER) {
                return Err("the prompt lists no user-level skill".to_string());
            }
            if !seen.contains(CONFIG_MARKER) {
                return Err("a trusted project's config is not applied".to_string());
            }
            Ok(())
        },
        |harness, launcher| {
            write_trust(launcher, &project, "untrusted")
                .map_err(|err| Unmeasured::Broken(err.to_string()))?;
            let seen = prompt_input(harness, launcher).map_err(Unmeasured::Broken)?;
            Ok(seen.contains(CODEX_SKILL_MARKER)
                && seen.contains(AGENTS_SKILL_MARKER)
                && !seen.contains(CONFIG_MARKER))
        },
    )
}

/// What `codex debug prompt-input` prints on stdout, from the project.
fn prompt_input(harness: &Harness, launcher: &Launcher<'_>) -> Result<String, String> {
    let output = launcher
        .run(&harness.path, &["debug", "prompt-input"])
        .map_err(|err| format!("`codex debug prompt-input` did not run: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "`codex debug prompt-input` exited with {}",
            output.status
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn write_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

fn skill(name: &str, marker: &str) -> String {
    format!("---\nname: {name}\ndescription: skill marker {marker}\n---\nbody\n")
}

/// The user-level skill, both project skills and the project config.
fn write_fixtures(launcher: &Launcher<'_>, project: &Path) -> io::Result<()> {
    write_file(
        &launcher.harness_home().join("skills/ctlskill/SKILL.md"),
        &skill("ctlskill", USER_MARKER),
    )?;
    write_file(
        &project.join(".codex/skills/projskill/SKILL.md"),
        &skill("projskill", CODEX_SKILL_MARKER),
    )?;
    write_file(
        &project.join(".agents/skills/agentskill/SKILL.md"),
        &skill("agentskill", AGENTS_SKILL_MARKER),
    )?;
    write_file(
        &project.join(".codex/config.toml"),
        &format!("developer_instructions = \"{CONFIG_MARKER}\"\n"),
    )
}

/// Writes the codex config with one explicit trust entry for `project`.
fn write_trust(launcher: &Launcher<'_>, project: &Path, level: &str) -> io::Result<()> {
    let key: PathBuf = project.to_path_buf();
    let key = key
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    write_file(
        &launcher.harness_home().join("config.toml"),
        &format!("[projects.\"{key}\"]\ntrust_level = \"{level}\"\n"),
    )
}
