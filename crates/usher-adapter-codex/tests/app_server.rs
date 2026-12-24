//! Story 1.10 part B: the reduced copy and the app-server read, against a stub program
//! named `codex`. Public API.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use usher_adapter_codex::{CodexRead, map_codex, reduce_config};
use usher_core::{SettingsMap, TrustState, UsherError};
use usher_knowledge::KnowledgeFile;
use usher_runner::ProcessRunner;
use usher_testkit::ScratchHome;

/// Every place a config file can carry a secret, each with its own marker.
const MARKED: &str = r#"
model = "kept-model"
notify = ["marker-notify"]

[shell_environment_policy.set]
TOKEN = "marker-shell"

[mcp_servers.local]
command = "tool"
args = ["--key", "marker-args"]
env = { KEY = "marker-env" }

[mcp_servers.remote]
url = "https://user:marker-url@example.test/mcp?t=marker-query"
bearer_token = "marker-bearer"
http_headers = { Authorization = "marker-header" }
http_headers_helper = "marker-helper"

[mcp_servers.remote.oauth]
client_secret = "marker-client-secret"

[model_providers.fixture]
name = "Fixture"
base_url = "https://marker-base@example.test"
model_catalog_url = "https://marker-catalog@example.test"
experimental_bearer_token = "marker-provider-bearer"
http_headers = { Authorization = "marker-provider-header" }
query_params = { key = "marker-param" }
auth = { command = "fetch", args = ["marker-auth"] }

[[hooks.Stop]]
command = "marker-hook"

[otel]
exporter = { otlp-http = { endpoint = "marker-otel", headers = { k = "marker-otel-header" } } }

[oauthAccount]
token = "marker-account"
"#;

#[test]
fn the_reduced_config_holds_no_marked_value_and_still_names_the_keys() {
    let reduced = reduce_config(MARKED).expect("the file parses");
    assert!(reduced.text.contains("kept-model"), "ordinary values stay");
    assert!(!reduced.text.contains("marker-"), "{}", reduced.text);
    assert!(
        !reduced.text.contains("otel"),
        "the telemetry table is dropped"
    );
    for key in [
        "mcp_servers.local.env.KEY",
        "model_providers.fixture.experimental_bearer_token",
    ] {
        assert!(reduced.left_out.iter().any(|k| k == key), "{key} is named");
    }
}

#[test]
fn a_config_that_does_not_parse_is_refused_without_its_text() {
    let refused = reduce_config("x = \"marker-broken\" oops").expect_err("refused");
    let shown = format!("{refused} {refused:?}");
    assert!(shown.contains("parse"), "{shown}");
    assert!(!shown.contains("marker-broken"));
}

struct Rig {
    scratch: ScratchHome,
}

impl Rig {
    /// A codex home holding `config` beside files that must stay behind, and a stub
    /// `codex` that records what it was given and answers the four requests.
    fn new(config: &str) -> Rig {
        let scratch = ScratchHome::new().expect("a scratch home");
        let rig = Rig { scratch };
        for dir in ["bin", "seen", "state", "repo/.codex", "real/sessions"] {
            fs::create_dir_all(rig.path(dir)).expect("dirs");
        }
        fs::write(rig.path("real/config.toml"), config).expect("config");
        for planted in [
            "real/auth.json",
            "real/history.jsonl",
            "real/sessions/s.jsonl",
        ] {
            fs::write(rig.path(planted), "marker-planted").expect("planted");
        }
        let root = rig.path("repo").display().to_string();
        let project = format!(r#"{{"type":"project","dotCodexFolder":"{root}/.codex"}}"#);
        let user = r#"{"type":"user","file":"__HOME__/config.toml"}"#;
        rig.reply(
            "2",
            &format!(
                r#"{{"id":2,"result":{{"config":{{"model":"kept-model","projects":{{"{root}":{{"trust_level":"untrusted"}}}}}},"origins":{{"model":{{"name":{user}}}}},"layers":[{{"name":{project},"config":{{}},"disabledReason":"untrusted"}},{{"name":{user},"config":{{"model":"kept-model","projects":{{"{root}":{{"trust_level":"untrusted"}}}}}}}}]}}}}"#
            ),
        );
        rig.reply("3", r#"{"id":3,"result":{"requirements":null}}"#);
        rig.reply(
            "4",
            &format!(
                r#"{{"id":4,"result":{{"data":[{{"cwd":"{root}","errors":[],"skills":[{{"name":"a","path":"{root}/.agents/skills/a/SKILL.md","scope":"repo","enabled":true}}]}}]}}}}"#
            ),
        );
        let stub = r#"#!/bin/sh
top="$(dirname "$0")/.."
echo "$@" > "$top/seen/args"
env > "$top/seen/env"
ls -A "$CODEX_HOME" > "$top/seen/listing"
ls -l "$CODEX_HOME/config.toml" > "$top/seen/mode"
cp "$CODEX_HOME/config.toml" "$top/seen/config.toml"
answer() { sed "s#__HOME__#$CODEX_HOME#g" "$top/reply$1"; }
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"method":"config/read"'*) answer 2 ;;
    *'"method":"configRequirements/read"'*) answer 3 ;;
    *'"method":"skills/list"'*) answer 4 ;;
  esac
done
"#;
        fs::write(rig.path("bin/codex"), stub).expect("stub");
        fs::set_permissions(rig.path("bin/codex"), fs::Permissions::from_mode(0o755))
            .expect("executable");
        rig
    }

    fn path(&self, rest: &str) -> PathBuf {
        self.scratch.root().join(rest)
    }

    fn reply(&self, n: &str, line: &str) {
        fs::write(self.path(&format!("reply{n}")), format!("{line}\n")).expect("reply");
    }

    fn seen(&self, name: &str) -> String {
        fs::read_to_string(self.path(&format!("seen/{name}"))).unwrap_or_default()
    }

    fn map(&self) -> Result<SettingsMap, UsherError> {
        let path = format!("{}:/usr/bin:/bin", self.path("bin").display());
        let runner = ProcessRunner::with_parent_environment(vec![
            ("PATH".to_string(), path),
            ("HOME".to_string(), "/marker-real-home".to_string()),
        ]);
        let embedded = KnowledgeFile::embedded().expect("embedded");
        map_codex(
            &embedded,
            &runner,
            &CodexRead {
                harness_version: "0.160.1",
                codex_home: &self.path("real"),
                directory: &self.path("repo"),
                repo: Some(self.path("repo")),
                state_dir: &self.path("state"),
            },
        )
    }

    fn state_is_empty(&self) -> bool {
        fs::read_dir(self.path("state"))
            .expect("state")
            .next()
            .is_none()
    }
}

#[test]
fn only_a_reduced_private_config_is_given_to_codex_and_then_removed() {
    let rig = Rig::new(MARKED);
    let map = rig.map().expect("a map");
    assert_eq!(rig.seen("args").trim(), "app-server");
    assert_eq!(rig.seen("listing").trim(), "config.toml");
    assert!(
        rig.seen("mode").starts_with("-rw-------"),
        "{}",
        rig.seen("mode")
    );
    assert!(rig.seen("config.toml").contains("kept-model"));
    assert!(!rig.seen("config.toml").contains("marker-"));
    let env = rig.seen("env");
    assert!(
        env.contains("CODEX_HOME=") && env.contains("TMPDIR="),
        "{env}"
    );
    assert!(
        !env.contains("marker-real-home"),
        "the real HOME is not passed"
    );
    assert!(!format!("{map:?}").contains("marker-"));
    assert!(
        map.readings
            .iter()
            .any(|r| r.key == "mcp_servers.local.env.KEY" && r.value.is_none()),
        "a key left out is still named"
    );
    assert!(rig.state_is_empty(), "the copy is removed");
}

#[test]
fn the_map_names_the_real_home_trust_and_the_repository_skills() {
    let rig = Rig::new("model = \"kept-model\"\n");
    let map = rig.map().expect("a map");
    let model = map
        .readings
        .iter()
        .find(|r| r.key == "model")
        .expect("model");
    assert_eq!(model.source_path, rig.path("real/config.toml"));
    assert_eq!(map.trust.map(|t| t.state), Some(TrustState::NotTrusted));
    assert_eq!(map.loaded_skills.len(), 1, "the project skill is loaded");
}

#[test]
fn an_unparsable_config_starts_nothing_and_leaves_no_copy() {
    let rig = Rig::new("x = oops oops");
    let refused = rig.map().expect_err("refused");
    assert!(refused.to_string().contains("parse"), "{refused}");
    assert_eq!(rig.seen("args"), "", "codex was not started");
    assert!(rig.state_is_empty());
}

#[test]
fn a_failed_config_read_is_an_error_and_leaves_no_copy() {
    let rig = Rig::new("model = \"kept-model\"\n");
    rig.reply(
        "2",
        r#"{"id":2,"error":{"code":-32603,"message":"fixture failure"}}"#,
    );
    let refused = rig.map().expect_err("refused");
    assert!(refused.to_string().contains("config/read"), "{refused}");
    assert!(rig.state_is_empty());
}

#[test]
fn a_link_to_another_file_name_is_not_copied() {
    let rig = Rig::new("");
    fs::create_dir_all(rig.path("linked")).expect("dir");
    std::os::unix::fs::symlink(rig.path("real/auth.json"), rig.path("linked/config.toml"))
        .expect("link");
    let runner = ProcessRunner::with_parent_environment(Vec::new());
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let refused = map_codex(
        &embedded,
        &runner,
        &CodexRead {
            harness_version: "0.160.1",
            codex_home: &rig.path("linked"),
            directory: &rig.path("repo"),
            repo: None,
            state_dir: &rig.path("state"),
        },
    )
    .expect_err("refused");
    assert!(refused.to_string().contains("link"), "{refused}");
    assert!(!format!("{refused:?}").contains("marker-planted"));
    assert!(Path::new(&rig.path("state")).exists() && rig.state_is_empty());
}
