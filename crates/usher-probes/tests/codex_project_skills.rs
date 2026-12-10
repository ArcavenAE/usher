//! The codex project-skills probe. The control shows that `codex debug
//! prompt-input` lists a user-level skill and applies a trusted project's
//! config. The claim marks the project untrusted with an explicit entry and
//! holds when both project skill folders still load and the project config
//! does not apply. A fake `codex` stands in for the harness.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use usher_probes::{
    fragment::{Date, Network},
    probes::codex_project_skills::probe_on,
};
use usher_testkit::ScratchHome;

fn today() -> Date {
    Date::new(2026, 12, 10).expect("a real date")
}

/// What the fake `codex` gets wrong, one at a time.
#[derive(Default, Clone, Copy)]
struct Flaw {
    /// Never lists the user-level control skill.
    no_user_skill: bool,
    /// Never applies the project config, even when trusted.
    ignores_trust: bool,
    /// Applies the project config whatever the trust entry says.
    leaks_project_config: bool,
    /// Does not list the `.codex/skills` project skill.
    no_codex_skills: bool,
    /// Does not list the `.agents/skills` project skill.
    no_agents_skills: bool,
    /// Prints the user-level skill on stderr instead of stdout.
    control_on_stderr: bool,
}

/// A `codex` that answers `--version` and `debug prompt-input` the way codex
/// 0.160.1 was observed to: user skills always, project skills from the
/// working directory, project config only for a trusted project.
fn fake_codex(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("codex");
    let user = if flaw.no_user_skill {
        String::new()
    } else if flaw.control_on_stderr {
        "[ -d \"$CODEX_HOME/skills/ctlskill\" ] && echo '- ctlskill: control skill marker CTL-7731' >&2".to_string()
    } else {
        "[ -d \"$CODEX_HOME/skills/ctlskill\" ] && echo '- ctlskill: control skill marker CTL-7731'"
            .to_string()
    };
    let codex_skill = if flaw.no_codex_skills {
        ""
    } else {
        "[ -f .codex/skills/projskill/SKILL.md ] && echo '- projskill: project skill marker PROJ-5521'"
    };
    let agents_skill = if flaw.no_agents_skills {
        ""
    } else {
        "[ -f .agents/skills/agentskill/SKILL.md ] && echo '- agentskill: agents skill marker AGENT-9913'"
    };
    let applies = if flaw.leaks_project_config {
        "true"
    } else if flaw.ignores_trust {
        "false"
    } else {
        "grep -q 'trust_level = \"trusted\"' \"$CODEX_HOME/config.toml\" 2>/dev/null"
    };
    let script = format!(
        r#"#!/bin/sh
case "$1 $2" in
  "--version "*) echo 'codex-cli 0.160.1' ;;
  "debug prompt-input")
    {user}
    case "$(pwd -P)" in
      */proj)
        {codex_skill}
        {agents_skill}
        if [ -f .codex/config.toml ] && {applies}; then
          echo 'developer: PROJCFG-MARK-4410'
        fi ;;
    esac ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    );
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

fn run_probe(scratch: &ScratchHome, flaw: Flaw) -> Result<String, String> {
    let bin = fake_codex(scratch, flaw);
    probe_on(Network::NotDenied, scratch, today(), Some(bin.as_os_str()))
        .map(|fragment| fragment.render())
        .map_err(|err| err.to_string())
}

fn measured(flaw: Flaw) -> (ScratchHome, String) {
    let scratch = ScratchHome::new().expect("scratch home");
    let rendered = run_probe(&scratch, flaw).expect("a measured result");
    (scratch, rendered)
}

#[test]
fn project_skills_load_and_the_project_config_does_not_and_the_probe_passes() {
    let (_scratch, rendered) = measured(Flaw::default());
    assert_eq!(
        rendered,
        r#"{ version = "0.160.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#
    );
}

#[test]
fn the_claim_writes_an_explicit_untrusted_entry_for_the_project_path() {
    let (scratch, _) = measured(Flaw::default());
    let project = scratch.root().join("proj");
    let config = fs::read_to_string(scratch.codex_home().join("config.toml"))
        .expect("the claim wrote a codex config");
    assert!(
        config.contains(&format!("[projects.\"{}\"]", project.display())),
        "no entry for the project path: {config}"
    );
    assert!(config.contains("trust_level = \"untrusted\""), "{config}");
    assert!(!config.contains("trust_level = \"trusted\""), "{config}");
}

#[test]
fn the_claim_writes_both_project_skill_folders_the_project_config_and_a_user_skill() {
    let (scratch, _) = measured(Flaw::default());
    let project = scratch.root().join("proj");
    for file in [
        project.join(".codex/skills/projskill/SKILL.md"),
        project.join(".agents/skills/agentskill/SKILL.md"),
        project.join(".codex/config.toml"),
        scratch.codex_home().join("skills/ctlskill/SKILL.md"),
    ] {
        assert!(file.is_file(), "the probe wrote no {}", file.display());
    }
    assert!(
        !scratch.codex_home().join("auth.json").exists(),
        "a probe home never holds credentials"
    );
}

#[test]
fn a_codex_that_applies_the_config_of_an_untrusted_project_is_a_failed_result() {
    let (scratch, rendered) = measured(Flaw {
        leaks_project_config: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert!(
        scratch.root().join("proj/.codex/config.toml").is_file(),
        "a failure must come from a claim that wrote a project config to leak"
    );
}

#[test]
fn a_missing_project_skill_folder_is_a_failed_result() {
    for flaw in [
        Flaw {
            no_codex_skills: true,
            ..Flaw::default()
        },
        Flaw {
            no_agents_skills: true,
            ..Flaw::default()
        },
    ] {
        let (scratch, rendered) = measured(flaw);
        assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
        assert!(
            scratch
                .root()
                .join("proj/.agents/skills/agentskill/SKILL.md")
                .is_file(),
            "a failure must come from a claim that wrote its fixtures"
        );
    }
}

#[test]
fn a_control_that_cannot_list_a_user_skill_is_not_run() {
    let scratch = ScratchHome::new().expect("scratch home");
    let err = run_probe(
        &scratch,
        Flaw {
            no_user_skill: true,
            ..Flaw::default()
        },
    )
    .expect_err("an instrument that lists no skill measures nothing");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_control_that_cannot_show_a_trusted_project_config_is_not_run() {
    let scratch = ScratchHome::new().expect("scratch home");
    let err = run_probe(
        &scratch,
        Flaw {
            ignores_trust: true,
            ..Flaw::default()
        },
    )
    .expect_err("an instrument that never shows project config cannot prove an untrusted state");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_marker_printed_on_stderr_does_not_count() {
    let scratch = ScratchHome::new().expect("scratch home");
    let err = run_probe(
        &scratch,
        Flaw {
            control_on_stderr: true,
            ..Flaw::default()
        },
    )
    .expect_err("the control reads stdout only");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}
