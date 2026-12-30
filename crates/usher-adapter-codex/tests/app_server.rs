//! Story 1.10 part B: the reduced copy and the app-server read, against a stub program
//! named `codex`. Public API.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use usher_adapter_codex::{CodexRead, map_codex, reduce_config};
use usher_core::{AppServer, NotObserved, ReadingStatus, SettingsMap, TrustState, UsherError};
use usher_knowledge::KnowledgeFile;
use usher_runner::ProcessRunner;
use usher_testkit::{ScratchHome, digest_tree};

/// Every place a config file can carry a secret, each with its own marker.
const MARKED: &str = r#"
model = "kept-model"
approval_policy = "on-request"
sandbox_mode = "read-only"
notify = ["marker-notify"]
openai_base_url = "https://marker-openai@example.test"
chatgpt_base_url = "https://marker-chatgpt@example.test"
experimental_realtime_ws_base_url = "wss://marker-ws@example.test"
experimental_realtime_webrtc_call_base_url = "https://marker-webrtc@example.test"
mcp_oauth_callback_url = "https://marker-callback@example.test"

[projects."/work/fixture-repo"]
trust_level = "trusted"

[agents]
max_threads = 7

[features]
kept_switch = true

[features.network_proxy]
proxy_url = "http://marker-proxy@example.test"
socks_url = "socks5://marker-socks@example.test"
credentials = "marker-proxy-credentials"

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
oauth_resource = "marker-resource"

[mcp_servers.remote.oauth]
client_secret = "marker-client-secret"
callback_url = "marker-oauth-callback"
authorization_server_issuer = "marker-issuer"

[plugins.fixture.mcp_servers.one.ema_auth]
url = "marker-ema-url"
authorization_server_issuer = "marker-ema-issuer"

[marketplaces.fixture]
source = "https://marker-market@example.test/repo.git"

[responses_api_metadata]
anything = "marker-metadata"

[desktop]
anything = "marker-desktop"

[future]
value = "marker-future"

[model_providers.fixture]
name = "Fixture"
base_url = "https://marker-base@example.test"
model_catalog_url = "https://marker-catalog@example.test"
experimental_bearer_token = "marker-provider-bearer"
http_headers = { Authorization = "marker-provider-header" }
query_params = { key = "marker-param" }
auth = { command = "fetch", args = ["marker-auth"] }

[model_providers.fixture.aws]
auth_refresh = { command = "marker-refresh", args = ["marker-refresh-arg"] }
credential_export = { command = "marker-export", args = ["marker-export-arg"] }

[model_providers.fixture.gateway_oauth]
authorization_url = "marker-authorize"
token_url = "marker-token-url"

[[hooks.Stop]]
command = "marker-hook"

[[hooks.Stop.hooks]]
command = "marker-inner-hook"
commandWindows = "marker-windows-hook"
input = "marker-hook-input"

[otel]
exporter = { otlp-http = { endpoint = "marker-otel", headers = { k = "marker-otel-header" } } }

[oauthAccount]
token = "marker-account"
"#;

/// Every place above that must be named as left out, itself or by a table holding it.
const LEFT_OUT: [&str; 37] = [
    "notify",
    "openai_base_url",
    "chatgpt_base_url",
    "experimental_realtime_ws_base_url",
    "experimental_realtime_webrtc_call_base_url",
    "mcp_oauth_callback_url",
    "features.network_proxy.proxy_url",
    "features.network_proxy.socks_url",
    "features.network_proxy.credentials",
    "shell_environment_policy.set.TOKEN",
    "mcp_servers.local.args",
    "mcp_servers.local.env.KEY",
    "mcp_servers.remote.url",
    "mcp_servers.remote.bearer_token",
    "mcp_servers.remote.http_headers.Authorization",
    "mcp_servers.remote.http_headers_helper",
    "mcp_servers.remote.oauth_resource",
    "mcp_servers.remote.oauth.client_secret",
    "mcp_servers.remote.oauth.callback_url",
    "mcp_servers.remote.oauth.authorization_server_issuer",
    "plugins.fixture.mcp_servers.one.ema_auth.url",
    "plugins.fixture.mcp_servers.one.ema_auth.authorization_server_issuer",
    "marketplaces.fixture.source",
    "responses_api_metadata.anything",
    "desktop.anything",
    "future.value",
    "model_providers.fixture.base_url",
    "model_providers.fixture.model_catalog_url",
    "model_providers.fixture.experimental_bearer_token",
    "model_providers.fixture.http_headers.Authorization",
    "model_providers.fixture.query_params.key",
    "model_providers.fixture.auth",
    "model_providers.fixture.aws",
    "model_providers.fixture.gateway_oauth",
    "hooks.Stop",
    "otel",
    "oauthAccount",
];

/// Whether `left_out` names `path` or a table that holds it.
fn covered(left_out: &[String], path: &str) -> bool {
    left_out.iter().any(|k| {
        k == path
            || path.starts_with(&format!("{k}."))
            || (path == "otel" && k.starts_with("otel."))
            || (path == "oauthAccount" && k.starts_with("oauthAccount."))
    })
}

#[test]
fn the_reduced_config_holds_no_marked_value_and_still_names_the_keys() {
    let reduced = reduce_config(MARKED).expect("the file parses");
    assert!(reduced.text.contains("kept-model"), "ordinary values stay");
    assert!(!reduced.text.contains("marker-"), "{}", reduced.text);
    assert!(
        !reduced.text.contains("otel"),
        "the telemetry table is dropped"
    );
    for key in LEFT_OUT {
        assert!(covered(&reduced.left_out, key), "{key} is named");
    }
    let copy: toml_edit::DocumentMut = reduced.text.parse().expect("the copy is TOML");
    let text = |path: &[&str]| {
        path.iter()
            .try_fold(copy.as_item(), |item, segment| item.get(segment))
            .map(|item| item.to_string().trim().to_string())
    };
    for (path, kept) in [
        (
            &["projects", "/work/fixture-repo", "trust_level"][..],
            "\"trusted\"",
        ),
        (&["approval_policy"][..], "\"on-request\""),
        (&["sandbox_mode"][..], "\"read-only\""),
        (&["agents", "max_threads"][..], "7"),
        (&["features", "kept_switch"][..], "true"),
    ] {
        assert_eq!(text(path).as_deref(), Some(kept), "{path:?} is kept");
    }
    for (server, transport) in [("local", "command"), ("remote", "url")] {
        let kept = text(&["mcp_servers", server, transport]).unwrap_or_default();
        assert!(kept.len() > 2, "{server} keeps a non-empty {transport}");
    }
    for path in [
        &["mcp_servers", "remote", "http_headers_helper"][..],
        &["mcp_servers", "remote", "oauth", "client_secret"][..],
    ] {
        assert_ne!(text(path).as_deref(), Some("\"\""), "{path:?} is not empty");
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
                r#"{{"id":4,"result":{{"data":[{{"cwd":"{root}","errors":[],"skills":[{{"name":"a","path":"{root}/.agents/skills/a/SKILL.md","scope":"repo","enabled":true,"description":"marker-description"}}]}}]}}}}"#
            ),
        );
        let stub = r#"#!/bin/sh
top="$(dirname "$0")/.."
ls -A . > "$top/seen/cwd-listing"
( cd .. && for f in .git/HEAD .hg meta/root; do [ -e "$f" ] && echo "$f"; done ) > "$top/seen/above-listing"
echo "$@" > "$top/seen/args"
pwd -P > "$top/seen/pwd"
env > "$top/seen/env"
ls -A "$CODEX_HOME" > "$top/seen/listing"
ls -l "$CODEX_HOME/config.toml" > "$top/seen/mode"
ls -ld "$CODEX_HOME" > "$top/seen/dirmode"
ls -A "$HOME" > "$top/seen/home-listing"
ls -A "$TMPDIR" > "$top/seen/tmp-listing"
cp "$CODEX_HOME/config.toml" "$top/seen/config.toml"
answer() { sed "s#__HOME__#$CODEX_HOME#g" "$top/reply$1"; }
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$top/seen/asked"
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
        self.map_with(&KnowledgeFile::embedded().expect("embedded"))
    }

    /// Maps the rig and checks that neither the codex home nor the repository changed.
    fn map_with(&self, knowledge: &KnowledgeFile) -> Result<SettingsMap, UsherError> {
        let path = format!("{}:/usr/bin:/bin", self.path("bin").display());
        let runner = ProcessRunner::with_parent_environment(vec![
            ("PATH".to_string(), path),
            ("HOME".to_string(), "/marker-real-home".to_string()),
            ("OPENAI_API_KEY".to_string(), "marker-variable".to_string()),
            ("CODEX_API_KEY".to_string(), "marker-variable".to_string()),
            (
                "CODEX_ACCESS_TOKEN".to_string(),
                "marker-variable".to_string(),
            ),
            ("CODEX_HOME".to_string(), "marker-variable".to_string()),
            ("MARVEL_SOCKET".to_string(), "marker-variable".to_string()),
        ]);
        let digests = || ["real", "repo"].map(|dir| digest_tree(&self.path(dir)).expect("digest"));
        let before = digests();
        let mapped = map_codex(
            knowledge,
            &runner,
            &CodexRead {
                harness_version: "0.160.1",
                codex_home: &self.path("real"),
                directory: &self.path("repo"),
                repo: Some(self.path("repo")),
                state_dir: &self.path("state"),
            },
        );
        assert!(
            before == digests(),
            "the home and the repository are unchanged"
        );
        mapped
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
    assert_eq!(
        rig.seen("args").trim(),
        "app-server -c features.plugins=false"
    );
    assert_eq!(rig.seen("listing").trim(), "config.toml");
    assert!(
        rig.seen("mode").starts_with("-rw-------"),
        "{}",
        rig.seen("mode")
    );
    assert!(
        rig.seen("dirmode").starts_with("drwx------"),
        "{}",
        rig.seen("dirmode")
    );
    assert!(rig.seen("config.toml").contains("kept-model"));
    assert!(!rig.seen("config.toml").contains("marker-"));
    let env = rig.seen("env");
    assert!(
        env.contains("CODEX_HOME=") && env.contains("TMPDIR="),
        "{env}"
    );
    assert!(
        !env.contains("marker-"),
        "nothing is inherited but PATH: {env}"
    );
    let value = |name: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}=")))
            .map(PathBuf::from)
    };
    for line in env.lines() {
        let name = line.split('=').next().unwrap_or_default();
        assert!(
            ["PATH", "HOME", "TMPDIR", "CODEX_HOME", "PWD", "SHLVL", "_"].contains(&name),
            "the child got {name}"
        );
    }
    let state = fs::canonicalize(rig.path("state")).expect("state");
    let dirs = ["HOME", "TMPDIR", "CODEX_HOME"].map(|name| value(name).expect(name));
    for dir in &dirs {
        assert!(
            dir.starts_with(&state) || dir.starts_with(rig.path("state")),
            "{dir:?} is in the state directory"
        );
    }
    assert!(dirs[0] != dirs[1] && dirs[1] != dirs[2] && dirs[0] != dirs[2]);
    assert_eq!(rig.seen("home-listing"), "", "HOME starts empty");
    assert_eq!(rig.seen("tmp-listing"), "", "TMPDIR starts empty");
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
    assert!(!format!("{:?}", map.loaded_skills).contains("marker-description"));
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
        r#"{"id":2,"error":{"code":-32603,"message":"marker-codex-message"}}"#,
    );
    let refused = rig.map().expect_err("refused");
    assert!(refused.to_string().contains("config/read"), "{refused}");
    assert!(refused.to_string().contains("-32603"), "{refused}");
    assert!(!format!("{refused} {refused:?}").contains("marker-codex-message"));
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

/// An app server that never starts.
struct Failing;

impl AppServer for Failing {
    fn exchange(
        &self,
        _env: &[(&str, &str)],
        _requests: &[(&str, serde_json::Value)],
        _deadline: std::time::Duration,
    ) -> Result<Vec<Result<serde_json::Value, String>>, String> {
        Err("the server did not answer in time".to_string())
    }
}

#[test]
fn a_server_that_fails_leaves_no_copy() {
    let rig = Rig::new("model = \"kept-model\"\n");
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let refused = map_codex(
        &embedded,
        &Failing,
        &CodexRead {
            harness_version: "0.160.1",
            codex_home: &rig.path("real"),
            directory: &rig.path("repo"),
            repo: None,
            state_dir: &rig.path("state"),
        },
    )
    .expect_err("refused");
    assert!(refused.to_string().contains("in time"), "{refused}");
    assert!(rig.state_is_empty());
}

#[test]
fn a_key_left_out_is_not_shown_as_the_persons_setting() {
    let rig = Rig::new("notify = [\"marker-notify\"]\n");
    let user = r#"{"type":"user","file":"__HOME__/config.toml"}"#;
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"notify":["stand-in-value"]}},"origins":{{"notify.0":{{"name":{user}}}}},"layers":[{{"name":{user},"config":{{"notify":["stand-in-value"]}}}}]}}}}"#
        ),
    );
    let knowledge = KnowledgeFile::parse(
        r#"schema_version = 6
sequence = 30

[[item]]
id = "codex.fx-notify"
harness = "codex"
layer = "fast"
class = "settings-keys"
versions = ">=0.160.1, <1.0.0"
summary = "A fixture key."
reference = { kind = "vendor-docs", locator = "https://example.test/docs/notify" }
last_verified = 2026-11-20
settings_key = { key = "notify", merge = "scalar", sensitive = false, scopes = ["any"] }
"#,
    )
    .expect("fixture");
    let map = rig.map_with(&knowledge).expect("a map");
    let notify: Vec<_> = map.readings.iter().filter(|r| r.key == "notify").collect();
    assert_eq!(notify.len(), 1, "named once");
    assert_eq!(notify[0].value, None);
    assert_ne!(notify[0].status, ReadingStatus::InEffect);
    assert!(
        notify[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("not given to codex")),
        "{:?}",
        notify[0].note
    );
}

#[test]
fn a_codex_home_with_no_config_file_is_still_mapped() {
    let rig = Rig::new("");
    fs::rename(rig.path("real/config.toml"), rig.path("set-aside.toml")).expect("set aside");
    rig.map().expect("a map");
    assert!(rig.state_is_empty());
}

#[test]
fn skills_that_could_not_be_read_are_said_to_be_unread() {
    let rig = Rig::new("");
    rig.reply(
        "4",
        r#"{"id":4,"error":{"code":-32601,"message":"marker-skills-message"}}"#,
    );
    let map = rig.map().expect("a map");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::SkillsNotRead(_))),
        "an empty list is not read as no skills"
    );
    assert!(!format!("{map:?}").contains("marker-skills-message"));
}

#[test]
fn a_link_to_a_config_file_is_followed() {
    let rig = Rig::new("model = \"kept-model\"\n");
    fs::create_dir_all(rig.path("dotfiles")).expect("dir");
    fs::rename(
        rig.path("real/config.toml"),
        rig.path("dotfiles/config.toml"),
    )
    .expect("move");
    std::os::unix::fs::symlink(
        rig.path("dotfiles/config.toml"),
        rig.path("real/config.toml"),
    )
    .expect("link");
    rig.map().expect("a map");
    assert!(rig.seen("config.toml").contains("kept-model"));
}

// codex answers skills/list with an error entry, not a failed request, when it cannot
// load the config for a directory.
#[test]
fn an_error_entry_in_skills_list_is_not_read_as_no_skills() {
    let rig = Rig::new("");
    rig.reply(
        "4",
        r#"{"id":4,"result":{"data":[{"cwd":"/x","skills":[],"errors":[{"path":"/x","message":"marker-load-message"}]}]}}"#,
    );
    let map = rig.map().expect("a map");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::SkillsNotRead(_))),
        "a config codex could not load is not read as no skills"
    );
    assert!(!format!("{map:?}").contains("marker-load-message"));
}

// Comments travel with a parsed value, and a comment can hold a token.
#[test]
fn a_comment_beside_a_kept_value_is_not_copied() {
    let config = "model = \"kept-model\" # marker-comment\nproject_root_markers = [\n  \".git\", # marker-after-first\n  # marker-between\n  \".hg\", # marker-after-last\n]\n\n[agents]\nmax_threads = 7 # marker-number\n\n[features]\nkept_switch = true # marker-switch\n";
    let reduced = reduce_config(config).expect("the file parses");
    for kept in ["kept-model", ".git", ".hg", "max_threads = 7"] {
        assert!(
            reduced.text.contains(kept),
            "{kept} stays: {}",
            reduced.text
        );
    }
    assert!(
        !format!("{reduced:?}").contains("marker-"),
        "{}",
        reduced.text
    );
}

/// Each top level key with a closed set, and one value of its set.
const CLOSED: [(&str, &str); 12] = [
    ("approval_policy", "on-request"),
    ("approvals_reviewer", "user"),
    ("sandbox_mode", "read-only"),
    ("web_search", "cached"),
    ("model_reasoning_effort", "high"),
    ("model_reasoning_summary", "concise"),
    ("model_verbosity", "low"),
    ("forced_login_method", "api"),
    ("cli_auth_credentials_store", "keyring"),
    ("file_opener", "vscode"),
    ("personality", "friendly"),
    ("service_tier", "fast"),
];

#[test]
fn a_value_outside_its_closed_set_is_left_out() {
    let nested = [
        ("[projects.\"/p\"]\ntrust_level", "projects./p.trust_level"),
        (
            "[model_providers.fixture]\nwire_api",
            "model_providers.fixture.wire_api",
        ),
    ];
    let top = CLOSED.map(|(key, _)| (key, key));
    for (written, name) in top.into_iter().chain(nested) {
        let reduced = reduce_config(&format!("{written} = \"marker-choice\"\n")).expect("parses");
        assert!(!reduced.text.contains("marker-"), "{name}");
        assert!(
            reduced.left_out.iter().any(|k| k.replace('"', "") == name),
            "{name} is named: {:?}",
            reduced.left_out
        );
    }
}

#[test]
fn a_value_inside_its_closed_set_is_kept() {
    let nested = [
        ("[projects.\"/p\"]\ntrust_level", "trusted"),
        ("[projects.\"/q\"]\ntrust_level", "untrusted"),
        ("[model_providers.fixture]\nwire_api", "responses"),
    ];
    for (written, value) in CLOSED.into_iter().chain(nested) {
        let reduced = reduce_config(&format!("{written} = \"{value}\"\n")).expect("parses");
        assert!(reduced.text.contains(value), "{written} {value} stays");
        assert!(reduced.left_out.is_empty(), "{:?}", reduced.left_out);
    }
}

#[test]
fn the_legacy_profile_key_is_left_out_with_why() {
    let reduced = reduce_config("profile = \"fixture\"\n").expect("parses");
    assert!(!reduced.text.contains("profile"));
    let rig = Rig::new("profile = \"fixture\"\n");
    let map = rig.map().expect("a map");
    let note = map
        .readings
        .iter()
        .find(|r| r.key == "profile")
        .and_then(|r| r.note.clone())
        .expect("profile is named");
    assert!(note.contains("refuses"), "{note}");
}

/// A user layer and a system layer as the stub sends them.
const USER: &str = r#"{"type":"user","file":"__HOME__/config.toml"}"#;
const SYSTEM: &str = r#"{"type":"system","file":"/etc/codex/config.toml"}"#;

fn listing(keys: &[&str]) -> KnowledgeFile {
    let mut text = String::from("schema_version = 6\nsequence = 30\n");
    for (n, key) in keys.iter().enumerate() {
        text.push_str(&format!(
            r#"
[[item]]
id = "codex.fx-{n}"
harness = "codex"
layer = "fast"
class = "settings-keys"
versions = ">=0.160.1, <1.0.0"
summary = "A fixture key."
reference = {{ kind = "vendor-docs", locator = "https://example.test/docs/{n}" }}
last_verified = 2026-11-20
settings_key = {{ key = "{key}", merge = "scalar", sensitive = false, scopes = ["any"] }}
"#
        ));
    }
    KnowledgeFile::parse(&text).expect("fixture")
}

#[test]
fn a_lower_layer_is_not_in_effect_when_the_users_value_was_left_out() {
    let rig = Rig::new("notify = [\"mine\"]\n");
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"notify":["theirs"]}},"origins":{{"notify.0":{{"name":{SYSTEM}}}}},"layers":[{{"name":{USER},"config":{{}}}},{{"name":{SYSTEM},"config":{{"notify":["theirs"]}}}}]}}}}"#
        ),
    );
    let map = rig.map_with(&listing(&["notify"])).expect("a map");
    let system = map
        .readings
        .iter()
        .find(|r| r.key == "notify" && r.layer == "system")
        .expect("the system row");
    assert_eq!(system.status, ReadingStatus::NotDecided);
    assert_eq!(system.value, None);
    assert!(system.note.is_some());
}

#[test]
fn a_higher_layer_stays_in_effect_when_the_users_value_was_left_out() {
    let rig = Rig::new("notify = [\"mine\"]\n");
    let project = r#"{"type":"project","dotCodexFolder":"/p/.codex"}"#;
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"notify":["theirs"]}},"origins":{{"notify.0":{{"name":{project}}}}},"layers":[{{"name":{project},"config":{{"notify":["theirs"]}}}},{{"name":{USER},"config":{{}}}}]}}}}"#
        ),
    );
    let map = rig.map_with(&listing(&["notify"])).expect("a map");
    let row = map
        .readings
        .iter()
        .find(|r| r.key == "notify" && r.layer == "project")
        .expect("the project row");
    assert_eq!(row.status, ReadingStatus::InEffect);
}

#[test]
fn a_skill_switch_usher_did_not_pass_on_is_not_stated() {
    let off = Rig::new("[[skills.config]]\npath = \"/x\"\nenabled = false\n");
    let map = off.map().expect("a map");
    assert_eq!(map.loaded_skills[0].enabled, None);
    let plain = Rig::new("").map().expect("a map");
    assert_eq!(plain.loaded_skills[0].enabled, Some(true));
}

#[test]
fn the_copy_path_does_not_survive_anywhere_in_the_map() {
    let rig = Rig::new("");
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"project_root_markers":["__HOME__/a"]}},"origins":{{"project_root_markers.0":{{"name":{USER}}}}},"layers":[{{"name":{{"type":"project","dotCodexFolder":"/p/.codex"}},"config":{{}},"disabledReason":"add p to __HOME__/config.toml"}},{{"name":{USER},"config":{{"project_root_markers":["__HOME__/a"]}}}}]}}}}"#
        ),
    );
    let map = rig
        .map_with(&listing(&["project_root_markers"]))
        .expect("a map");
    let shown = format!("{map:?}");
    assert!(!shown.contains("codex-read-"), "{shown}");
}

#[test]
fn a_string_that_only_shares_the_copys_prefix_is_not_rewritten() {
    let rig = Rig::new("");
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"model":"__HOME__-other"}},"origins":{{"model":{{"name":{USER}}}}},"layers":[{{"name":{USER},"config":{{"model":"__HOME__-other"}}}}]}}}}"#
        ),
    );
    let map = rig.map_with(&listing(&["model"])).expect("a map");
    let model = map
        .readings
        .iter()
        .find(|r| r.key == "model")
        .expect("model");
    let value = model
        .value
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("a value");
    assert!(value.ends_with("codex-home-other"), "{value}");
}

#[test]
fn a_directory_usher_cannot_prove_it_made_is_left_alone() {
    let rig = Rig::new("");
    let other = rig.path("state/codex-read-1-1-1");
    fs::create_dir_all(&other).expect("dir");
    fs::write(other.join("kept"), "x").expect("file");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    fs::File::open(&other)
        .and_then(|dir| dir.set_modified(old))
        .expect("an old directory");
    rig.map().expect("a map");
    assert!(other.join("kept").exists());
}

#[test]
fn a_failed_requirements_read_is_said_for_the_whole_map() {
    let rig = Rig::new("");
    rig.reply(
        "3",
        r#"{"id":3,"error":{"code":-32603,"message":"marker-req"}}"#,
    );
    let map = rig.map().expect("a map");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::RequirementsNotRead(_)))
    );
    assert!(!format!("{map:?}").contains("marker-req"));
}

#[test]
fn a_requirements_reply_with_no_field_is_said_for_the_whole_map() {
    let rig = Rig::new("");
    rig.reply("3", r#"{"id":3,"result":{}}"#);
    let map = rig.map().expect("a map");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::RequirementsNotRead(_)))
    );
}

#[test]
fn no_requirements_and_plugins_off_are_not_said() {
    for reply in [
        r#"{"id":3,"result":{"requirements":null}}"#,
        r#"{"id":3,"result":{"requirements":{"featureRequirements":{"plugins":false}}}}"#,
    ] {
        let rig = Rig::new("");
        rig.reply("3", reply);
        let map = rig.map().expect("a map");
        assert!(
            !map.not_observed.iter().any(|n| matches!(
                n,
                NotObserved::RequirementsNotRead(_) | NotObserved::PluginsForcedByRequirement
            )),
            "{reply}"
        );
    }
}

#[test]
fn a_requirement_that_forces_plugins_is_said() {
    let rig = Rig::new("");
    rig.reply(
        "3",
        r#"{"id":3,"result":{"requirements":{"featureRequirements":{"plugins":true}}}}"#,
    );
    let map = rig.map().expect("a map");
    assert!(
        map.not_observed
            .contains(&NotObserved::PluginsForcedByRequirement)
    );
}

#[test]
fn hook_trust_tables_give_no_rows() {
    let rig = Rig::new(
        "[hooks.state.\"/p/hooks.json:stop:0:0\"]\ntrusted_hash = \"sha256:x\"\n\n[[hooks.Stop]]\ncommand = \"x\"\n",
    );
    let map = rig.map().expect("a map");
    assert!(
        !map.readings
            .iter()
            .any(|r| r.key.starts_with("hooks.state"))
    );
    assert!(
        map.readings.iter().any(|r| r.key.starts_with("hooks.Stop")),
        "another hook is still named"
    );
}

#[test]
fn the_server_starts_in_usher_s_own_directory() {
    let rig = Rig::new("");
    rig.map().expect("a map");
    let state = fs::canonicalize(rig.path("state")).expect("state");
    assert!(
        PathBuf::from(rig.seen("pwd").trim()).starts_with(state),
        "{}",
        rig.seen("pwd")
    );
    let found = fs::read_to_string(rig.path("seen/cwd-listing")).expect("listed");
    assert_eq!(found, "", "the working directory starts empty");
}

// usher forces plugins off with a session flag; it is not the person's setting.
#[test]
fn the_flag_usher_passed_is_not_shown_as_a_setting() {
    let rig = Rig::new("[features]\nplugins = true\n");
    let flags = r#"{"type":"sessionFlags"}"#;
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"features":{{"plugins":false}}}},"origins":{{"features.plugins":{{"name":{flags}}}}},"layers":[{{"name":{flags},"config":{{"features":{{"plugins":false}}}}}},{{"name":{USER},"config":{{"features":{{"plugins":true}}}}}}]}}}}"#
        ),
    );
    let map = rig
        .map_with(&listing(&["features.plugins"]))
        .expect("a map");
    let rows: Vec<_> = map
        .readings
        .iter()
        .filter(|r| r.key == "features.plugins")
        .collect();
    assert_eq!(rows.len(), 1, "the person's row only");
    assert_eq!(rows[0].layer, "user");
    assert_eq!(rows[0].status, ReadingStatus::NotDecided);
    assert!(rows[0].note.is_some());
}

// A trust level outside its set is not given to codex, so codex cannot report the record.
#[test]
fn a_record_usher_did_not_pass_on_is_not_checked() {
    let rig = Rig::new("");
    let root = rig.path("repo").display().to_string();
    fs::write(
        rig.path("real/config.toml"),
        format!("[projects.\"{root}\"]\ntrust_level = \"marker-level\"\n"),
    )
    .expect("config");
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{}},"origins":{{}},"layers":[{{"name":{USER},"config":{{}}}}]}}}}"#
        ),
    );
    let map = rig.map().expect("a map");
    assert_eq!(map.trust.map(|t| t.state), Some(TrustState::NotChecked));
}

/// Maps `directory` with the codex home at `home`, both under the rig.
fn map_from(rig: &Rig, home: &str, directory: &str) -> SettingsMap {
    fs::create_dir_all(rig.path(home)).expect("home");
    fs::create_dir_all(rig.path(directory)).expect("directory");
    let path = format!("{}:/usr/bin:/bin", rig.path("bin").display());
    let runner = ProcessRunner::with_parent_environment(vec![("PATH".to_string(), path)]);
    map_codex(
        &KnowledgeFile::embedded().expect("embedded"),
        &runner,
        &CodexRead {
            harness_version: "0.160.1",
            codex_home: &rig.path(home),
            directory: &rig.path(directory),
            repo: None,
            state_dir: &rig.path("state"),
        },
    )
    .expect("a map")
}

fn git(rig: &Rig, directory: &str) {
    fs::create_dir_all(rig.path(directory).join(".git")).expect("git");
    fs::write(
        rig.path(directory).join(".git/HEAD"),
        "ref: refs/heads/main\n",
    )
    .expect("head");
}

// codex reads `.codex` from every directory up to the project root, and skips one only
// when it is its own home. Its home is the copy, so the real one is not skipped.
#[test]
fn codex_is_not_started_where_it_would_read_the_real_home() {
    for (directory, repository) in [("u", None), ("u/work/plain", Some("u"))] {
        let rig = Rig::new("");
        if let Some(repository) = repository {
            git(&rig, repository);
        }
        let map = map_from(&rig, "u/.codex", directory);
        assert_eq!(rig.seen("args"), "", "{directory}: codex was not started");
        assert!(
            map.not_observed
                .iter()
                .any(|n| matches!(n, NotObserved::CodexNotRun(why) if why.contains("codex home"))),
            "{directory}: the map says why"
        );
        assert!(map.readings.is_empty() && rig.state_is_empty());
    }
}

#[test]
fn codex_is_started_where_the_walk_stops_below_the_real_home() {
    for (directory, repositories) in [
        ("u/work/repo/sub", &["u", "u/work/repo"][..]),
        ("u/work/plain", &[][..]),
    ] {
        let rig = Rig::new("");
        for repository in repositories {
            git(&rig, repository);
        }
        let map = map_from(&rig, "u/.codex", directory);
        assert_ne!(rig.seen("args"), "", "{directory}: codex was started");
        assert!(
            !map.not_observed
                .iter()
                .any(|n| matches!(n, NotObserved::CodexNotRun(_))),
            "{directory}: no false note"
        );
    }
}

// At start codex walks up from its own working directory, so a project root has to be
// met before the walk leaves usher's private directory.
#[test]
fn the_walk_at_start_ends_inside_the_private_directory() {
    for (config, markers) in [
        ("", &[".git/HEAD"][..]),
        (
            "project_root_markers = [\".hg\"]\n",
            &[".git/HEAD", ".hg"][..],
        ),
        (
            "project_root_markers = [\"meta/root\"]\n",
            &[".git/HEAD", "meta/root"][..],
        ),
    ] {
        let rig = Rig::new(config);
        rig.map().expect("a map");
        let above = rig.seen("above-listing");
        for marker in markers {
            assert!(above.lines().any(|l| l == *marker), "{marker} in {above:?}");
        }
    }
}

#[test]
fn codex_is_not_started_by_links_or_the_users_own_markers() {
    use std::os::unix::fs::symlink;
    let refused = |rig: &Rig, home: &str, directory: &str, case: &str| {
        let map = map_from(rig, home, directory);
        assert_eq!(rig.seen("args"), "", "{case}: codex was not started");
        assert!(
            map.not_observed
                .iter()
                .any(|n| matches!(n, NotObserved::CodexNotRun(_))),
            "{case}: the map says why"
        );
    };

    let rig = Rig::new("");
    fs::create_dir_all(rig.path("u/.codex")).expect("home");
    symlink(rig.path("u"), rig.path("link")).expect("link");
    refused(&rig, "u/.codex", "link", "the directory is a link");

    let rig = Rig::new("");
    fs::create_dir_all(rig.path("dotfiles/codex")).expect("home");
    fs::create_dir_all(rig.path("u")).expect("dir");
    symlink(rig.path("dotfiles/codex"), rig.path("u/.codex")).expect("link");
    refused(&rig, "dotfiles/codex", "u", "the home is a link");

    // codex walks the path as written, so the link's parent is on the walk.
    let rig = Rig::new("");
    git(&rig, "u");
    fs::create_dir_all(rig.path("elsewhere/plain")).expect("dir");
    symlink(rig.path("elsewhere/plain"), rig.path("u/linked")).expect("link");
    refused(
        &rig,
        "u/.codex",
        "u/linked",
        "a link below the home's parent",
    );

    let rig = Rig::new("");
    fs::create_dir_all(rig.path("u/.codex")).expect("home");
    fs::write(
        rig.path("u/.codex/config.toml"),
        "project_root_markers = [\".hg\"]\n",
    )
    .expect("config");
    fs::create_dir_all(rig.path("u/.hg")).expect("marker");
    git(&rig, "u/work/repo");
    refused(&rig, "u/.codex", "u/work/repo", "the user's own marker");

    let rig = Rig::new("");
    git(&rig, "u");
    fs::create_dir_all(rig.path("u/work/plain/.git")).expect("no HEAD");
    refused(&rig, "u/.codex", "u/work/plain", "a .git without HEAD");
}

#[test]
fn an_empty_marker_list_reads_the_directory_alone() {
    let rig = Rig::new("");
    git(&rig, "u");
    fs::create_dir_all(rig.path("u/.codex")).expect("home");
    fs::write(
        rig.path("u/.codex/config.toml"),
        "project_root_markers = []\n",
    )
    .expect("config");
    map_from(&rig, "u/.codex", "u/work/plain");
    assert_ne!(rig.seen("args"), "", "codex was started");
}

#[test]
fn a_marker_that_points_elsewhere_is_left_out() {
    for marker in ["/marker-abs", "../marker-up", "a/../../marker-up", ""] {
        let reduced =
            reduce_config(&format!("project_root_markers = [\"{marker}\"]\n")).expect("parses");
        assert!(!reduced.text.contains("project_root_markers"), "{marker}");
        assert!(reduced.left_out.iter().any(|k| k == "project_root_markers"));
    }
    let rig = Rig::new("");
    let outside = rig.path("marker-outside");
    fs::write(
        rig.path("real/config.toml"),
        format!("project_root_markers = [\"{}\"]\n", outside.display()),
    )
    .expect("config");
    rig.map().expect("a map");
    assert!(
        !outside.exists(),
        "nothing is made outside usher's directory"
    );
}

/// Maps the rig's repository through a link to it, with a system layer that trusts the
/// real path and `user` written as the user's config, `__ROOT__` standing for that path.
fn linked_trust(user: &str) -> Option<TrustState> {
    let rig = Rig::new("");
    let real = fs::canonicalize(rig.path("repo"))
        .expect("repo")
        .display()
        .to_string();
    std::os::unix::fs::symlink(rig.path("repo"), rig.path("linked-repo")).expect("link");
    fs::write(
        rig.path("real/config.toml"),
        user.replace("__ROOT__", &real),
    )
    .expect("config");
    let system = format!(r#"{{"projects":{{"{real}":{{"trust_level":"trusted"}}}}}}"#);
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{}},"origins":{{}},"layers":[{{"name":{USER},"config":{{}}}},{{"name":{SYSTEM},"config":{system}}}]}}}}"#
        ),
    );
    let path = format!("{}:/usr/bin:/bin", rig.path("bin").display());
    let runner = ProcessRunner::with_parent_environment(vec![("PATH".to_string(), path)]);
    map_codex(
        &KnowledgeFile::embedded().expect("embedded"),
        &runner,
        &CodexRead {
            harness_version: "0.160.1",
            codex_home: &rig.path("real"),
            directory: &rig.path("linked-repo"),
            repo: Some(rig.path("linked-repo")),
            state_dir: &rig.path("state"),
        },
    )
    .expect("a map")
    .trust
    .map(|trust| trust.state)
}

// codex is not given the user's record, so what it reports for the root can be another
// layer's, whichever spelling of the root the record is under.
#[test]
fn a_record_left_out_under_the_resolved_path_is_not_checked() {
    for user in [
        "[projects.\"__ROOT__\"]\ntrust_level = \"Trusted\"\n",
        "[projects]\n\"__ROOT__\" = \"marker-malformed\"\n",
        "projects = \"marker-malformed\"\n",
    ] {
        assert_eq!(linked_trust(user), Some(TrustState::NotChecked), "{user}");
    }
}

#[test]
fn only_the_copys_own_paths_are_put_back() {
    let rig = Rig::new("");
    let kept = [
        "__HOME__ backup/file",
        "__HOME__._backup",
        "__HOME__, then",
        "/prefix__HOME__/config.toml",
    ];
    let values = serde_json::to_string(&kept).expect("json");
    let origins: Vec<String> = (0..kept.len())
        .map(|n| format!(r#""project_root_markers.{n}":{{"name":{USER}}}"#))
        .collect();
    let reason = "see __HOME__/config.toml and then add it to __HOME__/config.toml.";
    rig.reply(
        "2",
        &format!(
            r#"{{"id":2,"result":{{"config":{{"project_root_markers":{values}}},"origins":{{{}}},"layers":[{{"name":{{"type":"project","dotCodexFolder":"/p/.codex"}},"config":{{}},"disabledReason":"{reason}"}},{{"name":{USER},"config":{{"project_root_markers":{values}}}}}]}}}}"#,
            origins.join(",")
        ),
    );
    let map = rig
        .map_with(&listing(&["project_root_markers"]))
        .expect("a map");
    let value = map
        .readings
        .iter()
        .find(|r| r.key == "project_root_markers" && r.layer == "user")
        .and_then(|r| r.value.clone())
        .expect("a value");
    let shown: Vec<&str> = value
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(shown.len(), kept.len());
    for (shown, written) in shown.iter().zip(kept) {
        let tail = written.split("__HOME__").nth(1).expect("a tail");
        assert!(
            shown.contains("codex-read-") && shown.ends_with(tail),
            "{shown}"
        );
    }
    let real = rig.path("real/config.toml").display().to_string();
    let reason = &map.skipped_layers[0].reason;
    assert_eq!(reason.matches(&real).count(), 2, "{reason}");
    assert!(!reason.contains("codex-read-"), "{reason}");
}

/// Maps `u/work/plain` with the real home at `u/.codex`, whose config lists `marker`, and
/// with `made` present under `u`. Returns whether codex was started and why it was not.
fn walk_with(marker: &str, made: &str) -> (bool, String) {
    let rig = Rig::new("");
    fs::create_dir_all(rig.path("u/.codex")).expect("home");
    let value = serde_json::to_string(marker).expect("a string");
    fs::write(
        rig.path("u/.codex/config.toml"),
        format!("project_root_markers = [{value}]\n"),
    )
    .expect("config");
    if let Some(folder) = made.strip_suffix('/') {
        fs::create_dir_all(rig.path("u").join(folder)).expect("folder");
    } else {
        let file = rig.path("u").join(made);
        fs::create_dir_all(file.parent().expect("a parent")).expect("parent");
        fs::write(file, "x").expect("file");
    }
    let map = map_from(&rig, "u/.codex", "u/work/plain");
    let why = map.not_observed.iter().find_map(|n| match n {
        NotObserved::CodexNotRun(why) => Some(why.clone()),
        _ => None,
    });
    (!rig.seen("args").is_empty(), why.unwrap_or_default())
}

// A marker spelled any other way than its plain names joined by `/` is read by codex's own
// path rules, which usher does not copy. Each of these would otherwise reach the real home.
#[test]
fn a_marker_that_is_not_plain_stops_the_run() {
    for (marker, made) in [
        ("root.flag/", "root.flag"),
        ("root.flag/.", "root.flag"),
        ("./root.flag", "root.flag"),
        ("absent/../root.flag", "root.flag"),
        ("meta//root.flag", "meta/root.flag"),
        ("meta/./root.flag", "meta/root.flag"),
        ("~/a", "root.flag"),
        ("./.git", ".git/"),
        (".git/", ".git/"),
    ] {
        let (started, why) = walk_with(marker, made);
        assert!(!started, "{marker}: codex was started");
        assert!(
            why.contains(&format!("`{marker}`")),
            "{marker} is named: {why}"
        );
    }
}

#[test]
fn a_directory_that_cannot_be_resolved_stops_the_run() {
    let rig = Rig::new("");
    let map = map_as_written(&rig, "real", &rig.path("absent")).expect("a map");
    assert_eq!(rig.seen("args"), "", "codex was not started");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::CodexNotRun(why) if why.contains("resolved")))
    );
}

// It would be sent with replacement characters, which can name another directory.
#[cfg(target_os = "linux")]
#[test]
fn a_directory_that_is_not_utf_8_stops_the_run() {
    use std::os::unix::ffi::OsStrExt;
    let rig = Rig::new("");
    let directory = rig
        .path("work")
        .join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    fs::create_dir_all(&directory).expect("dir");
    let map = map_as_written(&rig, "real", &directory).expect("a map");
    assert_eq!(rig.seen("args"), "", "codex was not started");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::CodexNotRun(_)))
    );
}

// The request and the walk use one resolved path.
#[test]
fn codex_is_asked_about_the_resolved_directory() {
    let rig = Rig::new("");
    std::os::unix::fs::symlink(rig.path("repo"), rig.path("to-repo")).expect("link");
    map_as_written(&rig, "real", &rig.path("to-repo")).expect("a map");
    let asked = rig.seen("asked");
    let real = fs::canonicalize(rig.path("repo")).expect("repo");
    assert!(
        asked.contains(&format!("\"cwd\":\"{}\"", real.display())),
        "{asked}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_marker_that_differs_in_case_is_found_as_codex_finds_it() {
    let (started, why) = walk_with("Root.Flag", "root.flag");
    assert!(!started && why.contains("codex home"), "{why}");
}

// A map made from other markers than the user's would not be true.
#[test]
fn codex_is_not_started_for_a_marker_usher_cannot_carry() {
    for marker in [
        "a//b",
        "x/.",
        "",
        ".",
        "absent/..",
        "/abs",
        "../up",
        "a/../../up",
        "~",
        "~/x",
        "home",
        "Home/x",
        ".CODEX",
    ] {
        let (started, why) = walk_with(marker, "unrelated");
        assert!(!started, "{marker:?}: codex was started");
        assert!(why.contains("project_root_markers"), "{marker:?}: {why}");
    }
}

/// Maps `directory` as written, with the real home at `home`, creating nothing for it.
fn map_as_written(rig: &Rig, home: &str, directory: &Path) -> Result<SettingsMap, UsherError> {
    let path = format!("{}:/usr/bin:/bin", rig.path("bin").display());
    let runner = ProcessRunner::with_parent_environment(vec![("PATH".to_string(), path)]);
    map_codex(
        &KnowledgeFile::embedded().expect("embedded"),
        &runner,
        &CodexRead {
            harness_version: "0.160.1",
            codex_home: &rig.path(home),
            directory,
            repo: None,
            state_dir: &rig.path("state"),
        },
    )
}

// usher and codex would resolve it against different working directories.
#[test]
fn a_relative_directory_is_refused() {
    let rig = Rig::new("");
    let refused = map_as_written(&rig, "real", Path::new("work/plain")).expect_err("refused");
    assert!(refused.to_string().contains("absolute"), "{refused}");
    assert_eq!(rig.seen("args"), "");
}

// codex drops `..` from the text before the file system sees the path.
#[test]
fn a_directory_is_walked_as_codex_normalizes_it() {
    let rig = Rig::new("");
    git(&rig, "u");
    for dir in ["u/.codex", "u/work/plain", "far/a/b", "outside"] {
        fs::create_dir_all(rig.path(dir)).expect("dir");
    }
    std::os::unix::fs::symlink(rig.path("far/a/b"), rig.path("outside/l")).expect("link");
    let written = rig.path("outside/l/../../u/work/plain");
    let map = map_as_written(&rig, "u/.codex", &written).expect("a map");
    assert_eq!(rig.seen("args"), "", "codex was not started");
    assert!(
        map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::CodexNotRun(_)))
    );
}

#[test]
fn a_marker_that_cannot_be_made_is_named() {
    let rig = Rig::new("project_root_markers = [\".git/HEAD/x\"]\n");
    let refused = rig.map().expect_err("refused");
    assert!(refused.to_string().contains(".git/HEAD/x"), "{refused}");
    assert!(rig.state_is_empty());
}
