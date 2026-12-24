//! Story 1.10, part A: the reader over a `config/read` reply. The reply shapes are the ones
//! codex 0.160.1 sends for a scratch home, with the paths replaced. Public API.

use std::{
    fs,
    path::{Path, PathBuf},
};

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

    fn without_project_config() -> Fixture {
        let scratch = ScratchHome::new().expect("a scratch home");
        fs::create_dir_all(scratch.root().join("proj/.codex")).expect("the project folder");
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

    /// A second project layer, for a `.codex` folder deeper in the same repo.
    fn nested(&self, project_config: &str) -> (Value, PathBuf) {
        let folder = self.scratch.root().join("proj/sub/.codex");
        fs::create_dir_all(&folder).expect("the nested folder");
        let file = folder.join("config.toml");
        fs::write(&file, project_config).expect("the nested config");
        let name = json!({"type": "project", "dotCodexFolder": folder.display().to_string()});
        (name, file)
    }

    fn project_file(&self) -> PathBuf {
        self.scratch.root().join("proj/.codex/config.toml")
    }

    fn system(&self) -> Value {
        let file = self.scratch.root().join("etc/config.toml");
        json!({"type": "system", "file": file.display().to_string()})
    }

    fn project(&self) -> Value {
        json!({"type": "project", "dotCodexFolder": self.folder()})
    }

    fn user(&self) -> Value {
        json!({"type": "user", "file": self.user_file(), "profile": null})
    }

    /// A reply with the project, user and system layers, in the order codex sends them.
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
                {"name": self.system(), "version": "sha256:0", "config": {}},
            ],
        })
    }
}

fn read(reply: &Value) -> SettingsMap {
    map_config_read(&knowledge(), VERSION, reply).expect("a well formed reply is read")
}

/// A reply made of the given layers, highest first, with these origins.
fn layered(layers: &[(&Value, Value)], origins: &[(&str, &Value)]) -> Value {
    let layers: Vec<Value> = layers
        .iter()
        .map(|(name, config)| json!({"name": name, "version": "sha256:0", "config": config}))
        .collect();
    let origins: serde_json::Map<String, Value> = origins
        .iter()
        .map(|(key, name)| {
            (
                key.to_string(),
                json!({"name": name, "version": "sha256:0"}),
            )
        })
        .collect();
    json!({"config": {}, "origins": origins, "layers": layers})
}

/// Each reading of `key` as its layer, status and value, in map order.
fn rows(map: &SettingsMap, key: &str) -> Vec<(String, ReadingStatus, Option<Value>)> {
    readings(map, key)
        .iter()
        .map(|r| (r.layer.clone(), r.status, r.value.clone()))
        .collect()
}

fn row(
    layer: &str,
    status: ReadingStatus,
    value: Option<Value>,
) -> (String, ReadingStatus, Option<Value>) {
    (layer.to_string(), status, value)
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
    assert_eq!(map.harness_version.as_deref(), Some(VERSION));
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
    assert_eq!(
        rows(&map, "model_verbosity"),
        vec![
            row("project", ReadingStatus::Unread, None),
            row("user", ReadingStatus::InEffect, Some(json!("high"))),
        ],
        "a disabled layer's value is not read and the user value applies"
    );
}

#[test]
fn a_project_key_codex_leaves_out_is_declared_and_ignored() {
    let fx = Fixture::new("model_verbosity = \"low\"\nnotify = [\"marker-program\"]\n");
    let map = read(&trusted(&fx));
    let notify = readings(&map, "notify");
    assert_eq!(notify.len(), 1, "the declared key is shown once");
    assert_eq!(notify[0].layer, "project");
    assert_eq!(notify[0].status, ReadingStatus::Unread);
    assert_eq!(notify[0].method, ReadingMethod::Rebuilt);
    assert_eq!(notify[0].value, None);
    assert_eq!(notify[0].source_path, fx.project_file());
    assert!(!format!("{map:?}").contains("marker-program"));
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
    assert_eq!(
        rows(&map, "mcp_servers.docs.command"),
        vec![row("user", ReadingStatus::ValueNotRead, None)],
        "an unlisted key has no value"
    );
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

// codex refuses the whole read when a trusted project file does not parse, so this is
// the file changing between the harness's read and usher's cross-check.
#[test]
fn a_project_file_that_stops_parsing_after_the_read_is_named_as_not_read() {
    let fx = Fixture::new("notify = [\"marker-program\" oops\n");
    let map = read(&trusted(&fx));
    let reason = map.not_observed.iter().find_map(|n| match n {
        NotObserved::FileNotRead {
            layer,
            path,
            reason,
        } if layer == "project" && *path == fx.project_file() => Some(reason.clone()),
        _ => None,
    });
    assert!(
        reason.is_some(),
        "the cross-check that could not run is named"
    );
    assert!(
        !format!("{map:?}").contains("marker-program"),
        "the reason quotes no byte of the file"
    );
    assert_eq!(
        rows(&map, "model"),
        vec![row(
            "user",
            ReadingStatus::InEffect,
            Some(json!("scratch-model"))
        )],
        "what codex reported is still read"
    );
}

#[test]
fn a_project_folder_without_a_config_file_is_not_a_failed_read() {
    let fx = Fixture::without_project_config();
    let map = read(&fx.reply(
        json!({}),
        json!({"model": "scratch-model"}),
        &[("model", fx.user())],
    ));
    assert_eq!(readings(&map, "model").len(), 1, "the user key is read");
    assert!(
        !map.not_observed
            .iter()
            .any(|n| matches!(n, NotObserved::FileNotRead { .. })),
        "an absent file is not a file that could not be read"
    );
}

// This reply is made up: codex has not been seen to name a lower layer as the origin
// over an enabled higher one.
#[test]
fn the_origin_decides_when_a_higher_layer_also_holds_the_key() {
    let fx = Fixture::new("model = \"project-model\"\n");
    let map = read(&fx.reply(
        json!({"model": "project-model"}),
        json!({"model": "user-model"}),
        &[("model", fx.user())],
    ));
    assert_eq!(
        rows(&map, "model"),
        vec![
            row("project", ReadingStatus::Unread, None),
            row("user", ReadingStatus::InEffect, Some(json!("user-model"))),
        ],
        "codex names the user layer, so the higher layer's value is not read"
    );
}

// codex 0.160.1 keeps the lower layer's origin for an element index the higher,
// shorter list does not reach.
#[test]
fn a_shorter_higher_list_replaces_the_lower_one_despite_a_leftover_origin() {
    let fx = Fixture::new("project_doc_fallback_filenames = [\"C.md\"]\n");
    let map = read(&fx.reply(
        json!({"project_doc_fallback_filenames": ["C.md"]}),
        json!({"project_doc_fallback_filenames": ["A.md", "B.md"]}),
        &[
            ("project_doc_fallback_filenames.0", fx.project()),
            ("project_doc_fallback_filenames.1", fx.user()),
        ],
    ));
    assert_eq!(
        rows(&map, "project_doc_fallback_filenames"),
        vec![
            row("project", ReadingStatus::InEffect, Some(json!(["C.md"]))),
            row(
                "user",
                ReadingStatus::Shadowed,
                Some(json!(["A.md", "B.md"]))
            ),
        ],
        "the project list is in effect and the user list is shadowed"
    );
}

// codex 0.160.1 sends an effective empty list here while both element origins still
// name the user layer.
#[test]
fn an_empty_higher_list_replaces_the_lower_one_although_every_origin_names_the_lower() {
    let fx = Fixture::new("project_doc_fallback_filenames = []\n");
    let map = read(&fx.reply(
        json!({"project_doc_fallback_filenames": []}),
        json!({"project_doc_fallback_filenames": ["A.md", "B.md"]}),
        &[
            ("project_doc_fallback_filenames.0", fx.user()),
            ("project_doc_fallback_filenames.1", fx.user()),
        ],
    ));
    assert_eq!(
        rows(&map, "project_doc_fallback_filenames"),
        vec![
            row("project", ReadingStatus::InEffect, Some(json!([]))),
            row(
                "user",
                ReadingStatus::Shadowed,
                Some(json!(["A.md", "B.md"]))
            ),
        ],
        "the empty project list is in effect and the user list is shadowed"
    );
}

#[test]
fn nested_project_layers_are_told_apart_by_their_files() {
    let fx = Fixture::new("model_verbosity = \"medium\"\n");
    let (nested, nested_file) = fx.nested("model_verbosity = \"low\"\n");
    let map = read(&layered(
        &[
            (&nested, json!({"model_verbosity": "low"})),
            (&fx.project(), json!({"model_verbosity": "medium"})),
            (&fx.user(), json!({"model_verbosity": "high"})),
        ],
        &[("model_verbosity", &nested)],
    ));
    let got: Vec<_> = readings(&map, "model_verbosity")
        .iter()
        .map(|r| (r.source_path.clone(), r.status))
        .collect();
    assert_eq!(
        got,
        vec![
            (nested_file, ReadingStatus::InEffect),
            (fx.project_file(), ReadingStatus::Shadowed),
            (PathBuf::from(fx.user_file()), ReadingStatus::Shadowed),
        ],
        "each project layer has its own file and only the nearest is in effect"
    );
}

#[test]
fn an_empty_list_with_no_origin_is_still_read() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(json!({}), json!({"notify": []}), &[]));
    assert_eq!(
        rows(&map, "notify"),
        vec![row("user", ReadingStatus::InEffect, Some(json!([])))],
        "an empty list has no element origin and is still set"
    );
}

#[test]
fn a_server_name_with_a_dot_is_quoted_in_the_key() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"mcp_servers": {"a.b": {"command": "tool"}}}),
        &[("mcp_servers.a.b.command", fx.user())],
    ));
    assert_eq!(
        rows(&map, "mcp_servers.\"a.b\".command"),
        vec![row("user", ReadingStatus::ValueNotRead, None)],
        "the key says where the server name starts and ends"
    );
}

// Trust records are not shown in the map. Neither the recorded path nor the trust value
// appears, in a key or anywhere else.
#[test]
fn a_trust_record_leaves_no_path_and_no_value_in_the_map() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({
            "model": "scratch-model",
            "projects": {"/work/fixture-other-repo": {"trust_level": "trusted"}},
        }),
        &[
            ("model", fx.user()),
            ("projects./work/fixture-other-repo.trust_level", fx.user()),
        ],
    ));
    assert_eq!(readings(&map, "model").len(), 1, "the rest is read");
    let shown = format!("{map:?}");
    assert!(!shown.contains("fixture-other-repo"), "no recorded path");
    assert!(!shown.contains("trusted"), "no trust value");
}

// A layer type usher does not know is named and not guessed: its keys are listed as not
// checked with no value, and the reply is still read.
#[test]
fn an_unknown_layer_type_is_named_and_its_keys_are_not_checked() {
    let fx = Fixture::new("");
    let unknown = json!({"type": "fixtureFutureLayer"});
    let map = read(&layered(
        &[
            (&unknown, json!({"model_verbosity": "low"})),
            (
                &fx.user(),
                json!({"model_verbosity": "high", "model": "scratch-model"}),
            ),
        ],
        &[("model_verbosity", &unknown), ("model", &fx.user())],
    ));
    assert_eq!(
        rows(&map, "model_verbosity"),
        vec![
            row("fixtureFutureLayer", ReadingStatus::NotChecked, None),
            row("user", ReadingStatus::Shadowed, Some(json!("high"))),
        ],
        "the unknown layer is not dropped and gives no value"
    );
    assert!(
        map.skipped_layers
            .iter()
            .any(|s| s.layer == "fixtureFutureLayer" && s.reason.contains("does not know")),
        "the unknown layer is named with why"
    );
    assert_eq!(rows(&map, "model")[0].1, ReadingStatus::InEffect);
}

fn refused(reply: &Value) -> bool {
    map_config_read(&knowledge(), VERSION, reply).is_err()
}

#[test]
fn a_reply_with_null_layers_is_refused() {
    let reply = json!({"config": {}, "origins": {}, "layers": null});
    assert!(refused(&reply), "without layers there is no provenance");
}

// Asked without layers, codex leaves the field out.
#[test]
fn a_reply_with_no_layers_field_is_refused() {
    let reply = json!({"config": {}, "origins": {}});
    assert!(refused(&reply), "without layers there is no provenance");
}

// A layer with no name cannot be placed, so the whole reply is refused.
#[test]
fn a_layer_with_no_name_refuses_the_reply() {
    let reply = json!({
        "config": {},
        "origins": {},
        "layers": [{"version": "sha256:0", "config": {"model": "scratch-model"}}],
    });
    assert!(
        refused(&reply),
        "a nameless layer is neither dropped nor guessed"
    );
}
