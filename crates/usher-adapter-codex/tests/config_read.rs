//! Story 1.10, part A: the reader over a `config/read` reply. The reply shapes are the ones
//! codex 0.160.1 sends for a scratch home, with the paths replaced. Public API.

use std::{fs, path::Path};

use serde_json::{Value, json};
use usher_adapter_codex::{HARNESS, map_config_read};
use usher_core::{NotObserved, ReadingMethod, ReadingStatus, SettingReading, SettingsMap};
use usher_knowledge::KnowledgeFile;
use usher_testkit::ScratchHome;

const VERSION: &str = "0.160.1";

fn knowledge() -> KnowledgeFile {
    let keys = [
        ("fx-model", "model", false),
        ("fx-verbosity", "model_verbosity", false),
        ("fx-notify", "notify", false),
        ("fx-fallbacks", "project_doc_fallback_filenames", false),
        ("fx-instructions", "developer_instructions", true),
    ];
    let mut text = String::from("schema_version = 6\nsequence = 30\n");
    for (id, key, sensitive) in keys {
        text.push_str(&format!(
            r#"
[[item]]
id = "codex.{id}"
harness = "codex"
layer = "fast"
class = "settings-keys"
versions = ">=0.160.1, <1.0.0"
summary = "A fixture key."
reference = {{ kind = "vendor-docs", locator = "https://example.test/docs/{id}" }}
last_verified = 2026-11-20
settings_key = {{ key = "{key}", merge = "scalar", sensitive = {sensitive}, scopes = ["any"] }}
"#
        ));
    }
    KnowledgeFile::parse(&text).expect("the fixture knowledge parses")
}

/// A scratch directory with a user config path and a project `.codex` folder holding `text`.
struct Fixture {
    scratch: ScratchHome,
}

impl Fixture {
    fn new(project_config: &str) -> Fixture {
        let scratch = ScratchHome::new().expect("a scratch home");
        let folder = scratch.root().join("proj/.codex");
        fs::create_dir_all(&folder).expect("the project folder");
        fs::write(folder.join("config.toml"), project_config).expect("the project config");
        Fixture { scratch }
    }

    fn folder(&self) -> String {
        self.scratch
            .root()
            .join("proj/.codex")
            .display()
            .to_string()
    }

    fn user_file(&self) -> String {
        self.scratch
            .codex_home()
            .join("config.toml")
            .display()
            .to_string()
    }

    fn project(&self) -> Value {
        json!({"type": "project", "dotCodexFolder": self.folder()})
    }

    fn user(&self) -> Value {
        json!({"type": "user", "file": self.user_file(), "profile": null})
    }

    /// A reply with the project layer above the user layer, as codex orders them.
    fn reply(&self, project: Value, user: Value, origins: &[(&str, Value)]) -> Value {
        let origins: serde_json::Map<String, Value> = origins
            .iter()
            .map(|(key, name)| {
                (
                    key.to_string(),
                    json!({"name": name, "version": "sha256:0"}),
                )
            })
            .collect();
        json!({
            "config": {},
            "origins": origins,
            "layers": [
                {"name": self.project(), "version": "sha256:0", "config": project},
                {"name": self.user(), "version": "sha256:0", "config": user},
            ],
        })
    }
}

fn read(reply: &Value) -> SettingsMap {
    map_config_read(&knowledge(), VERSION, reply).expect("a well formed reply is read")
}

fn readings<'a>(map: &'a SettingsMap, key: &str) -> Vec<&'a SettingReading> {
    map.readings.iter().filter(|r| r.key == key).collect()
}

fn trusted(fx: &Fixture) -> Value {
    fx.reply(
        json!({"model_verbosity": "low"}),
        json!({"model": "scratch-model", "model_verbosity": "high"}),
        &[("model_verbosity", fx.project()), ("model", fx.user())],
    )
}

#[test]
fn the_value_in_effect_carries_the_layer_its_origin_names() {
    let fx = Fixture::new("model_verbosity = \"low\"\n");
    let map = read(&trusted(&fx));
    let model = readings(&map, "model");
    assert_eq!(model.len(), 1, "one layer sets model");
    assert_eq!(model[0].layer, "user");
    assert_eq!(model[0].source_path, Path::new(&fx.user_file()));
    assert_eq!(model[0].method, ReadingMethod::HarnessReported);
    assert_eq!(model[0].status, ReadingStatus::InEffect);
    assert_eq!(model[0].value, Some(json!("scratch-model")));
    assert_eq!(map.harness, HARNESS);
}

#[test]
fn a_lower_layer_that_sets_the_same_key_is_shadowed() {
    let fx = Fixture::new("model_verbosity = \"low\"\n");
    let map = read(&trusted(&fx));
    let got: Vec<_> = readings(&map, "model_verbosity")
        .iter()
        .map(|r| (r.layer.as_str(), r.status, r.value.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("project", ReadingStatus::InEffect, Some(json!("low"))),
            ("user", ReadingStatus::Shadowed, Some(json!("high"))),
        ],
        "the project layer is in effect and the user value is shadowed"
    );
}

#[test]
fn a_disabled_layer_is_skipped_with_the_reason_codex_gives() {
    let fx = Fixture::new("model_verbosity = \"low\"\n");
    let mut reply = fx.reply(
        json!({"model_verbosity": "low"}),
        json!({"model_verbosity": "high"}),
        &[("model_verbosity", fx.user())],
    );
    reply["layers"][0]["disabledReason"] = json!("proj is marked as untrusted");
    let map = read(&reply);
    assert_eq!(map.skipped_layers.len(), 1, "the disabled layer is named");
    assert_eq!(map.skipped_layers[0].layer, "project");
    assert_eq!(map.skipped_layers[0].reason, "proj is marked as untrusted");
    let got: Vec<_> = readings(&map, "model_verbosity")
        .iter()
        .map(|r| (r.layer.as_str(), r.status))
        .collect();
    assert_eq!(
        got,
        vec![
            ("project", ReadingStatus::Unread),
            ("user", ReadingStatus::InEffect),
        ],
        "a disabled layer's value is not read and the user value applies"
    );
}

#[test]
fn a_project_key_codex_leaves_out_is_declared_and_ignored() {
    let fx = Fixture::new("model_verbosity = \"low\"\nnotify = [\"true\"]\n");
    let map = read(&trusted(&fx));
    let notify = readings(&map, "notify");
    assert_eq!(notify.len(), 1, "the declared key is shown once");
    assert_eq!(notify[0].layer, "project");
    assert_eq!(notify[0].status, ReadingStatus::Unread);
    assert_eq!(notify[0].method, ReadingMethod::Rebuilt);
    assert_eq!(notify[0].value, None);
    assert!(
        notify[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("ignored")),
        "the note says codex ignored the declared key"
    );
    assert_eq!(
        readings(&map, "model_verbosity")[0].status,
        ReadingStatus::InEffect,
        "a declared key codex does report is not called ignored"
    );
}

#[test]
fn an_unlisted_key_is_named_and_its_value_is_not_kept() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"mcp_servers": {"docs": {"command": "tool", "env": {"PLACEHOLDER": "not-a-secret"}}}}),
        &[
            ("mcp_servers.docs.command", fx.user()),
            ("mcp_servers.docs.env.PLACEHOLDER", fx.user()),
        ],
    ));
    let env = readings(&map, "mcp_servers.docs.env.PLACEHOLDER");
    assert_eq!(env.len(), 1, "the key is listed by name");
    assert_eq!(env[0].status, ReadingStatus::ValueNotRead);
    assert_eq!(env[0].value, None);
    assert_eq!(readings(&map, "mcp_servers.docs.command").len(), 1);
    assert!(
        !format!("{map:?}").contains("not-a-secret"),
        "no part of the map holds the environment value"
    );
}

#[test]
fn a_sensitive_key_is_in_effect_with_no_value() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"developer_instructions": "private words"}),
        &[("developer_instructions", fx.user())],
    ));
    let got = readings(&map, "developer_instructions");
    assert_eq!(got.len(), 1, "the sensitive key is listed");
    assert_eq!(got[0].status, ReadingStatus::InEffect);
    assert_eq!(got[0].value, None);
    assert!(!format!("{map:?}").contains("private words"));
}

#[test]
fn a_list_key_whose_origins_are_per_element_is_one_reading() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"project_doc_fallback_filenames": ["A.md", "B.md"]}),
        &[
            ("project_doc_fallback_filenames.0", fx.user()),
            ("project_doc_fallback_filenames.1", fx.user()),
        ],
    ));
    let got = readings(&map, "project_doc_fallback_filenames");
    assert_eq!(got.len(), 1, "one reading for the list");
    assert_eq!(got[0].status, ReadingStatus::InEffect);
    assert_eq!(got[0].value, Some(json!(["A.md", "B.md"])));
}

#[test]
fn a_managed_preference_layer_is_named_by_its_domain_and_key() {
    let fx = Fixture::new("");
    let name = json!({"type": "mdm", "domain": "com.example.codex", "key": "config"});
    let map = read(&json!({
        "config": {},
        "origins": {"model": {"name": name, "version": "sha256:0"}},
        "layers": [{"name": name, "version": "sha256:0", "config": {"model": "managed-model"}}],
    }));
    let got = readings(&map, "model");
    assert_eq!(got.len(), 1, "the managed layer's key is read");
    assert_eq!(got[0].layer, "mdm");
    assert_eq!(got[0].source_path, Path::new("com.example.codex:config"));
    drop(fx);
}

#[test]
fn a_project_file_that_does_not_parse_is_named_as_not_read() {
    let fx = Fixture::new("notify = [\n");
    let map = read(&trusted(&fx));
    assert!(
        map.not_observed.iter().any(|n| matches!(
            n,
            NotObserved::FileNotRead { layer, .. } if layer == "project"
        )),
        "the cross-check that could not run is named"
    );
}

#[test]
fn a_reply_without_layers_is_refused() {
    let reply = json!({"config": {}, "origins": {}, "layers": null});
    let got = map_config_read(&knowledge(), VERSION, &reply);
    assert!(
        got.is_err(),
        "without layers there is no provenance to report"
    );
}
