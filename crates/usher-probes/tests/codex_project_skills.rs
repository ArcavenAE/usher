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

/// A scratch home built under a symlinked base, so its literal path and its
/// canonical path differ on every host, whatever the host's own tmp is. The
/// inner home drops first; the outer one is kept alive for its lifetime.
struct Linked {
    inner: ScratchHome,
    _outer: ScratchHome,
}

impl std::ops::Deref for Linked {
    type Target = ScratchHome;
    fn deref(&self) -> &ScratchHome {
        &self.inner
    }
}

fn linked() -> Linked {
    let outer = ScratchHome::new().expect("outer scratch home");
    let real = outer.root().join("real");
    let link = outer.root().join("link");
    fs::create_dir(&real).expect("real base");
    std::os::unix::fs::symlink(&real, &link).expect("symlinked base");
    let inner = ScratchHome::new_in(&link).expect("scratch home under the symlinked base");
    Linked {
        inner,
        _outer: outer,
    }
}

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
    /// Lists the project skills only in a run whose project is trusted.
    skills_only_when_trusted: bool,
    /// Prints the project skills on stderr instead of stdout.
    project_skills_on_stderr: bool,
    /// Prints the applied project config on stderr instead of stdout.
    project_config_on_stderr: bool,
    /// Prints the project config on stderr for an untrusted project, as well
    /// as on stdout for a trusted one.
    untrusted_config_on_stderr: bool,
    /// Prints everything the claim looks for, then exits nonzero, in the
    /// untrusted run.
    untrusted_run_exits_nonzero: bool,
}

/// A `codex` that answers `--version` and `debug prompt-input` the way codex
/// 0.160.1 was observed to: user skills always, project skills from the
/// working directory, project config only for a trusted project. The trust
/// state is the `trust_level` under the `[projects."<key>"]` table whose key
/// is the canonical working directory (`pwd -P`), as codex 0.160.1 keys it
/// (observed: a `/private/tmp/..` key trusts, the same path through the
/// `/tmp` symlink does not). To pin the claim to the untrusted run, the
/// default fake lists no project skills in the trusted control run: it lists
/// them only when the project is untrusted. Each run in the project appends
/// `<key> <trust>` to `$HOME/runs.log`.
fn fake_codex(scratch: &ScratchHome, flaw: Flaw) -> PathBuf {
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    let path = bin.join("codex");
    let user_out = if flaw.control_on_stderr { " >&2" } else { "" };
    let skill_out = if flaw.project_skills_on_stderr {
        " >&2"
    } else {
        ""
    };
    let cfg_out = if flaw.project_config_on_stderr {
        " >&2"
    } else {
        ""
    };
    let user = if flaw.no_user_skill {
        String::new()
    } else {
        format!(
            "[ -d \"$CODEX_HOME/skills/ctlskill\" ] && echo '- ctlskill: control skill marker CTL-7731'{user_out}"
        )
    };
    let codex_skill = if flaw.no_codex_skills {
        String::new()
    } else {
        format!(
            "[ -f .codex/skills/projskill/SKILL.md ] && echo '- projskill: project skill marker PROJ-5521'{skill_out}"
        )
    };
    let agents_skill = if flaw.no_agents_skills {
        String::new()
    } else {
        format!(
            "[ -f .agents/skills/agentskill/SKILL.md ] && echo '- agentskill: agents skill marker AGENT-9913'{skill_out}"
        )
    };
    let skills_when = if flaw.skills_only_when_trusted {
        "trusted"
    } else {
        "untrusted"
    };
    let applies = if flaw.leaks_project_config {
        "true"
    } else if flaw.ignores_trust {
        "false"
    } else {
        "[ \"$trust\" = trusted ]"
    };
    let untrusted_leak = if flaw.untrusted_config_on_stderr {
        "{ [ \"$trust\" = untrusted ] && echo 'developer: PROJCFG-MARK-4410' >&2; } || :"
    } else {
        ":"
    };
    let exit_code = if flaw.untrusted_run_exits_nonzero {
        "{ [ \"$trust\" = untrusted ] && exit 3; } || :"
    } else {
        ":"
    };
    let script = r#"#!/bin/sh
case "$1 $2" in
  "--version "*) echo 'codex-cli 0.160.1' ;;
  "debug prompt-input")
    @USER@
    case "$(pwd -P)" in
      */proj)
        key="$(pwd -P)"
        trust=$(awk -v k="[projects.\"$key\"]" '$0==k{t=1;next} /^\[/{t=0} t && /^trust_level/{gsub(/.*= *"|".*/,""); print; exit}' "$CODEX_HOME/config.toml" 2>/dev/null)
        echo "$key $trust" >> "$HOME/runs.log"
        if [ "$trust" = @SKILLS_WHEN@ ]; then
          @CODEX_SKILL@
          @AGENTS_SKILL@
        fi
        if [ -f .codex/config.toml ] && @APPLIES@; then
          echo 'developer: PROJCFG-MARK-4410'@CFG_OUT@
        fi
        @UNTRUSTED_LEAK@
        @EXIT_CODE@ ;;
    esac ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#
    .replace("@USER@", &user)
    .replace("@SKILLS_WHEN@", skills_when)
    .replace("@CODEX_SKILL@", &codex_skill)
    .replace("@AGENTS_SKILL@", &agents_skill)
    .replace("@APPLIES@", applies)
    .replace("@CFG_OUT@", cfg_out)
    .replace("@UNTRUSTED_LEAK@", untrusted_leak)
    .replace("@EXIT_CODE@", exit_code);
    fs::write(&path, script).expect("script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    bin
}

/// The `trust_level` value under the `[projects."<key>"]` table, and nowhere
/// else in the file.
fn trust_level_under(config: &str, key: &str) -> Option<String> {
    let header = format!("[projects.\"{key}\"]");
    let mut in_table = false;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_table = line == header;
        } else if in_table && let Some(rest) = line.strip_prefix("trust_level") {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            return Some(value.trim_matches('"').to_string());
        }
    }
    None
}

/// The project directory as codex keys it: canonical, so `/private/tmp/..`
/// where the scratch root is spelled `/tmp/..`.
fn canonical_project(scratch: &ScratchHome) -> String {
    fs::canonicalize(scratch.root().join("proj"))
        .expect("the claim created the project directory")
        .display()
        .to_string()
}

/// A failed result counts only when the claim ran: it wrote the untrusted
/// entry for the project and the project's skills.
fn assert_claim_ran(scratch: &ScratchHome) {
    let config = fs::read_to_string(scratch.codex_home().join("config.toml"))
        .expect("the claim wrote a codex config");
    assert_eq!(
        trust_level_under(&config, &canonical_project(scratch)).as_deref(),
        Some("untrusted"),
        "{config}"
    );
    assert!(
        scratch
            .root()
            .join("proj/.codex/skills/projskill/SKILL.md")
            .is_file()
    );
}

fn run_probe(scratch: &ScratchHome, flaw: Flaw) -> Result<String, String> {
    let bin = fake_codex(scratch, flaw);
    probe_on(Network::NotDenied, scratch, today(), Some(bin.as_os_str()))
        .map(|fragment| fragment.render())
        .map_err(|err| err.to_string())
}

fn measured(flaw: Flaw) -> (Linked, String) {
    let scratch = linked();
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
    let config = fs::read_to_string(scratch.codex_home().join("config.toml"))
        .expect("the claim wrote a codex config");
    let key = canonical_project(&scratch);
    assert_eq!(
        trust_level_under(&config, &key).as_deref(),
        Some("untrusted"),
        "no untrusted entry under the canonical project key: {config}"
    );
    assert!(!config.contains("trust_level = \"trusted\""), "{config}");
}

#[test]
fn the_control_trusts_and_the_claim_distrusts_the_same_canonical_project_key() {
    let (scratch, _) = measured(Flaw::default());
    let key = canonical_project(&scratch);
    assert_ne!(
        key,
        scratch.root().join("proj").display().to_string(),
        "control: the scratch root is spelled through a symlink on this host, so the keys differ"
    );
    let runs = fs::read_to_string(scratch.home().join("runs.log")).unwrap_or_default();
    assert_eq!(
        runs,
        format!("{key} trusted\n{key} untrusted\n"),
        "the control run is trusted and the claim run untrusted, for one key"
    );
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
    assert_claim_ran(&scratch);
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
        assert_claim_ran(&scratch);
    }
}

#[test]
fn a_control_that_cannot_list_a_user_skill_is_not_run() {
    let scratch = linked();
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
    let scratch = linked();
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
    let scratch = linked();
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

#[test]
fn skills_read_from_the_trusted_control_run_do_not_pass_the_claim() {
    let (scratch, rendered) = measured(Flaw {
        skills_only_when_trusted: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn project_skills_printed_on_stderr_do_not_count() {
    let (scratch, rendered) = measured(Flaw {
        project_skills_on_stderr: true,
        ..Flaw::default()
    });
    assert!(rendered.contains(r#"outcome = "failed""#), "{rendered}");
    assert_claim_ran(&scratch);
}

#[test]
fn a_project_config_shown_only_on_stderr_leaves_the_control_not_run() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            project_config_on_stderr: true,
            ..Flaw::default()
        },
    )
    .expect_err("the control reads stdout only");
    assert!(err.starts_with("not run: the control failed"), "{err}");
}

#[test]
fn a_project_config_marker_on_stderr_of_the_untrusted_run_is_not_a_leak() {
    let (_scratch, rendered) = measured(Flaw {
        untrusted_config_on_stderr: true,
        ..Flaw::default()
    });
    assert_eq!(
        rendered,
        r#"{ version = "0.160.1", outcome = "passed", date = 2026-12-10, network = "not denied" }"#
    );
}

#[test]
fn a_claim_run_that_exits_nonzero_is_not_run_whatever_it_printed() {
    let scratch = linked();
    let err = run_probe(
        &scratch,
        Flaw {
            untrusted_run_exits_nonzero: true,
            ..Flaw::default()
        },
    )
    .expect_err("a crashed codex's partial stdout is not a measurement");
    assert!(err.starts_with("not run:"), "{err}");
    assert!(
        !err.starts_with("not run: the control failed"),
        "the control run exits 0; only the claim run may fail: {err}"
    );
    assert!(err.contains("exited with"), "{err}");
}
