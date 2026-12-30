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
        ("fx-approval", "approval_policy", false),
        ("fx-workspace", "forced_chatgpt_workspace_id", false),
        ("fx-login-shell", "allow_login_shell", false),
        ("fx-threads", "agents.max_threads", false),
        (
            "fx-concurrent",
            "agents.max_concurrent_threads_per_session",
            false,
        ),
        ("fx-extensions", "extensions", false),
        ("fx-token-hint", "extensions.token_hint", true),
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

/// The reply's effective `config` for these layer tables, highest first: tables merge and
/// any other value is replaced by the higher layer's.
fn effective(highest_first: &[&Value]) -> Value {
    fn merge(into: &mut Value, over: &Value) {
        match (into, over) {
            (Value::Object(into), Value::Object(over)) => {
                for (key, value) in over {
                    merge(into.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
            (into, over) => *into = over.clone(),
        }
    }
    let mut config = json!({});
    for layer in highest_first.iter().rev() {
        merge(&mut config, layer);
    }
    config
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
            "config": effective(&[&project, &user]),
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
    let tables: Vec<&Value> = layers.iter().map(|(_, config)| config).collect();
    let config = effective(&tables);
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
    json!({"config": config, "origins": origins, "layers": layers})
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
    reply["config"] = json!({"model_verbosity": "high"});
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
fn a_project_key_codex_leaves_out_is_declared_and_not_reported() {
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
            .is_some_and(|n| n.contains("did not report")),
        "the note says codex did not report the key for this layer"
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
        "config": {"model": "managed-model"},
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
    let mut reply = fx.reply(
        json!({"model": "project-model"}),
        json!({"model": "user-model"}),
        &[("model", fx.user())],
    );
    reply["config"] = json!({"model": "user-model"});
    let map = read(&reply);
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

/// The one reading of `key` from `layer`.
fn one<'a>(map: &'a SettingsMap, key: &str, layer: &str) -> &'a SettingReading {
    let found: Vec<_> = readings(map, key)
        .into_iter()
        .filter(|r| r.layer == layer)
        .collect();
    assert_eq!(found.len(), 1, "one {layer} reading of {key}");
    found[0]
}

fn not_decided(map: &SettingsMap, key: &str, layer: &str, why: &str) {
    let reading = one(map, key, layer);
    assert_eq!(reading.status, ReadingStatus::NotDecided, "{why}");
    assert_eq!(
        reading.value, None,
        "no value when it is not decided: {why}"
    );
    assert!(reading.note.is_some(), "the note says why: {why}");
}

#[test]
fn a_credential_key_inside_a_listed_list_does_not_reach_the_map() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"extensions": [{"oauthAccount": {"token": "fixture-credential-marker"}}]}),
        &[("extensions.0.oauthAccount.token", fx.user())],
    ));
    assert_eq!(readings(&map, "extensions").len(), 1, "the key is named");
    assert!(
        !format!("{map:?}").contains("fixture-credential-marker"),
        "a credential inside a listed list is not kept"
    );
}

#[test]
fn a_sensitive_key_inside_a_listed_list_does_not_reach_the_map() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"extensions": [[{"token_hint": "fixture-sensitive-marker"}]]}),
        &[("extensions.0.0.token_hint", fx.user())],
    ));
    assert_eq!(readings(&map, "extensions").len(), 1, "the key is named");
    assert!(
        !format!("{map:?}").contains("fixture-sensitive-marker"),
        "a sensitive value inside a listed list is not kept"
    );
}

/// A system layer holding a string and a user layer holding `list` at the same key, with
/// the origins codex sends: the string's own origin stays behind.
fn string_replaced_by(fx: &Fixture, list: Value) -> SettingsMap {
    let (system, user) = (fx.system(), fx.user());
    let elements = list.as_array().map_or(0, Vec::len);
    let mut reply = layered(
        &[
            (&user, json!({"forced_chatgpt_workspace_id": list})),
            (&system, json!({"forced_chatgpt_workspace_id": "lower"})),
        ],
        &[("forced_chatgpt_workspace_id", &system)],
    );
    if elements > 0 {
        reply["origins"]["forced_chatgpt_workspace_id.0"] =
            json!({"name": user, "version": "sha256:0"});
    }
    read(&reply)
}

#[test]
fn a_higher_list_beats_a_lower_string_despite_its_leftover_origin() {
    let fx = Fixture::new("");
    let map = string_replaced_by(&fx, json!(["higher"]));
    assert_eq!(
        rows(&map, "forced_chatgpt_workspace_id"),
        vec![
            row("user", ReadingStatus::InEffect, Some(json!(["higher"]))),
            row("system", ReadingStatus::Shadowed, Some(json!("lower"))),
        ],
        "the list replaced the string"
    );
}

#[test]
fn a_higher_empty_list_beats_a_lower_string_despite_its_origin() {
    let fx = Fixture::new("");
    let map = string_replaced_by(&fx, json!([]));
    assert_eq!(
        rows(&map, "forced_chatgpt_workspace_id"),
        vec![
            row("user", ReadingStatus::InEffect, Some(json!([]))),
            row("system", ReadingStatus::Shadowed, Some(json!("lower"))),
        ],
        "the empty list replaced the string"
    );
}

#[test]
fn a_higher_table_beats_a_lower_string_despite_its_leftover_origin() {
    let fx = Fixture::new("");
    let (project, user) = (fx.project(), fx.user());
    let map = read(&layered(
        &[
            (
                &project,
                json!({"approval_policy": {"granular": {"rules": true}}}),
            ),
            (&user, json!({"approval_policy": "on-request"})),
        ],
        &[
            ("approval_policy", &user),
            ("approval_policy.granular.rules", &project),
        ],
    ));
    assert_eq!(
        rows(&map, "approval_policy"),
        vec![
            row("project", ReadingStatus::NotDecided, None),
            row("user", ReadingStatus::Shadowed, Some(json!("on-request"))),
        ],
        "the string is not in effect under a higher table"
    );
}

// A managed requirement changes the effective value and removes the key's origin.
#[test]
fn a_single_value_that_a_requirement_changed_is_not_decided() {
    let fx = Fixture::new("");
    let mut reply = fx.reply(json!({}), json!({"allow_login_shell": true}), &[]);
    reply["config"] = json!({"allow_login_shell": false});
    let map = read(&reply);
    not_decided(
        &map,
        "allow_login_shell",
        "user",
        "codex uses another value",
    );
}

#[test]
fn a_single_value_with_no_origin_is_not_decided_even_when_config_agrees() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(json!({}), json!({"allow_login_shell": true}), &[]));
    not_decided(&map, "allow_login_shell", "user", "codex names no layer");
}

#[test]
fn an_effective_value_that_differs_from_the_winner_is_not_decided() {
    let fx = Fixture::new("");
    let mut reply = fx.reply(
        json!({}),
        json!({"model": "scratch-model", "notify": ["a"]}),
        &[("model", fx.user()), ("notify.0", fx.user())],
    );
    reply["config"] = json!({"model": "other-model", "notify": ["b"]});
    let map = read(&reply);
    not_decided(&map, "model", "user", "the string differs");
    not_decided(&map, "notify", "user", "the list differs");
}

#[test]
fn a_key_the_effective_config_does_not_hold_is_not_decided() {
    let fx = Fixture::new("");
    let mut reply = fx.reply(
        json!({}),
        json!({"model": "scratch-model"}),
        &[("model", fx.user())],
    );
    for config in [json!({}), json!({"model": null})] {
        reply["config"] = config;
        let map = read(&reply);
        not_decided(&map, "model", "user", "codex reports no value for it");
    }
}

#[test]
fn a_sensitive_value_does_not_leak_through_the_comparison() {
    let fx = Fixture::new("");
    let mut reply = fx.reply(
        json!({}),
        json!({"developer_instructions": "layer-marker"}),
        &[("developer_instructions", fx.user())],
    );
    reply["config"] = json!({"developer_instructions": "effective-marker"});
    let map = read(&reply);
    not_decided(&map, "developer_instructions", "user", "the values differ");
    let shown = format!("{map:?}");
    assert!(!shown.contains("layer-marker"), "not the layer's value");
    assert!(!shown.contains("effective-marker"), "not the effective one");
}

#[test]
fn an_origin_naming_a_layer_without_the_key_is_not_decided() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"model": "scratch-model"}),
        &[("model", fx.system())],
    ));
    not_decided(&map, "model", "user", "codex names another layer");
}

// codex keeps each layer's own spelling and names origins by the newer one.
#[test]
fn two_spellings_of_one_setting_are_not_both_in_effect() {
    let fx = Fixture::new("[agents]\nmax_threads = 2\n");
    let mut reply = fx.reply(
        json!({"agents": {"max_threads": 2}}),
        json!({"agents": {"max_concurrent_threads_per_session": 4}}),
        &[("agents.max_concurrent_threads_per_session", fx.project())],
    );
    reply["config"] = json!({"agents": {"max_concurrent_threads_per_session": 2}});
    let map = read(&reply);
    not_decided(
        &map,
        "agents.max_concurrent_threads_per_session",
        "user",
        "codex uses the project's value under the other spelling",
    );
    assert_ne!(
        one(&map, "agents.max_threads", "project").status,
        ReadingStatus::Shadowed,
        "the value codex uses is not called shadowed"
    );
}

/// The `model` row and recorded version of a user reply read with `version`.
fn model_read_with(version: &str) -> (Option<String>, SettingReading) {
    let fx = Fixture::new("");
    let reply = fx.reply(
        json!({}),
        json!({"model": "scratch-model"}),
        &[("model", fx.user())],
    );
    let map = map_config_read(&knowledge(), version, &reply).expect("the reply is read");
    let model = one(&map, "model", "user").clone();
    (map.harness_version, model)
}

#[test]
fn a_version_that_does_not_parse_is_said_in_the_note() {
    for text in ["codex-cli 0.160.1", "not-a-version"] {
        let (version, model) = model_read_with(text);
        assert_eq!(version, None, "`{text}` is not a known version");
        assert_eq!(model.value, None);
        assert!(
            model.note.as_deref().is_some_and(|n| n.contains("version")),
            "the note for `{text}` names the version, got {:?}",
            model.note
        );
    }
}

#[test]
fn a_version_no_knowledge_covers_is_said_in_the_note() {
    let (version, model) = model_read_with("1.0.0");
    assert_eq!(version.as_deref(), Some("1.0.0"));
    assert_eq!(model.value, None);
    assert!(
        model.note.as_deref().is_some_and(|n| n.contains("version")),
        "the note names the version, got {:?}",
        model.note
    );
}

// Hook trust records are keyed by the hook's source path.
#[test]
fn a_hook_trust_record_leaves_no_path_and_no_hash_in_the_map() {
    let record = "[[hooks.Stop]]\nmatcher = \"fixture\"\n\n[hooks.state.\"/work/fixture-project-hook:stop:0:0\"]\ntrusted_hash = \"sha256:fixture\"\n";
    let fx = Fixture::new(record);
    let map = read(&fx.reply(
        json!({}),
        json!({
            "model": "scratch-model",
            "hooks": {"Stop": [{"matcher": "fixture"}], "state": {"/work/fixture-user-hook:stop:0:0": {"trusted_hash": "sha256:fixture"}}},
        }),
        &[("model", fx.user())],
    ));
    assert_eq!(readings(&map, "model").len(), 1, "the rest is read");
    let shown = format!("{map:?}");
    assert!(!shown.contains("fixture-user-hook"), "no layer record");
    assert!(!shown.contains("fixture-project-hook"), "no file record");
    assert!(!shown.contains("trusted_hash"), "no record field");
    for layer in ["project", "user"] {
        one(&map, "hooks.Stop", layer);
    }
}

#[test]
fn a_credential_key_is_named_and_not_opened() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"oauthAccount": {"token": "fixture-credential-marker"}}),
        &[("oauthAccount.token", fx.user())],
    ));
    assert_eq!(
        rows(&map, "oauthAccount"),
        vec![row("user", ReadingStatus::ValueNotRead, None)],
    );
    assert!(!format!("{map:?}").contains("fixture-credential-marker"));
}

/// Why the project file was not read, if it was not.
fn not_read(map: &SettingsMap, file: &Path) -> Option<String> {
    map.not_observed.iter().find_map(|n| match n {
        NotObserved::FileNotRead { path, reason, .. } if path == file => Some(reason.clone()),
        _ => None,
    })
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_project_file_is_not_followed() {
    let fx = Fixture::without_project_config();
    let outside = fx.scratch.root().join("outside.toml");
    fs::write(&outside, "outside_marker = 1\n").expect("the outside file");
    std::os::unix::fs::symlink(&outside, fx.project_file()).expect("the link");
    let map = read(&trusted(&fx));
    assert!(not_read(&map, &fx.project_file()).is_some());
    assert!(!format!("{map:?}").contains("outside_marker"));
}

#[cfg(unix)]
#[test]
#[allow(
    clippy::disallowed_types,
    reason = "the test makes a fifo with mkfifo and never runs a usher command"
)]
fn a_pipe_in_place_of_the_project_file_is_not_opened() {
    let fx = Fixture::without_project_config();
    let made = std::process::Command::new("mkfifo")
        .arg(fx.project_file())
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "the pipe is made");
    let map = read(&trusted(&fx));
    assert!(not_read(&map, &fx.project_file()).is_some());
}

#[test]
fn a_project_file_over_the_limit_is_not_read() {
    let mut text = String::from("large_marker = 1\n");
    text.push_str(&"#".repeat(1024 * 1024));
    let fx = Fixture::new(&text);
    let map = read(&trusted(&fx));
    assert!(not_read(&map, &fx.project_file()).is_some());
    assert!(!format!("{map:?}").contains("large_marker"));
}

#[test]
fn a_project_layer_without_an_absolute_folder_refuses_the_reply() {
    for name in [
        json!({"type": "project"}),
        json!({"type": "project", "dotCodexFolder": ""}),
        json!({"type": "project", "dotCodexFolder": "proj/.codex"}),
    ] {
        let reply = layered(&[(&name, json!({}))], &[]);
        assert!(refused(&reply), "{name} names no place to read");
    }
}

#[test]
fn a_nested_listed_key_codex_uses_is_in_effect() {
    let fx = Fixture::new("");
    let map = read(&fx.reply(
        json!({}),
        json!({"agents": {"max_concurrent_threads_per_session": 4}}),
        &[("agents.max_concurrent_threads_per_session", fx.user())],
    ));
    assert_eq!(
        rows(&map, "agents.max_concurrent_threads_per_session"),
        vec![row("user", ReadingStatus::InEffect, Some(json!(4)))],
    );
}

// codex keeps the table in the disabled layer and names the user layer as the origin.
#[test]
fn a_table_in_a_disabled_layer_does_not_replace_the_user_string() {
    let fx = Fixture::new("");
    let mut reply = fx.reply(
        json!({"approval_policy": {"granular": {"rules": true}}}),
        json!({"approval_policy": "on-request"}),
        &[("approval_policy", fx.user())],
    );
    reply["layers"][0]["disabledReason"] = json!("proj is marked as untrusted");
    reply["config"] = json!({"approval_policy": "on-request"});
    let map = read(&reply);
    assert_eq!(
        rows(&map, "approval_policy"),
        vec![
            row("project", ReadingStatus::Unread, None),
            row("user", ReadingStatus::InEffect, Some(json!("on-request"))),
        ],
        "a disabled layer replaces nothing"
    );
}

/// The map of a clean project `extensions` list over a user list holding `lower`.
fn clean_list_over(lower: Value) -> SettingsMap {
    let fx = Fixture::new("");
    read(&fx.reply(
        json!({"extensions": ["clean"]}),
        json!({"extensions": lower}),
        &[("extensions.0", fx.project())],
    ))
}

#[test]
fn a_credential_key_inside_a_shadowed_list_does_not_reach_the_map() {
    let map = clean_list_over(json!([{"oauthAccount": {"token": "fixture-credential-marker"}}]));
    assert_eq!(readings(&map, "extensions").len(), 2, "both layers named");
    assert!(
        !format!("{map:?}").contains("fixture-credential-marker"),
        "a credential inside a shadowed list is not kept"
    );
}

#[test]
fn a_sensitive_key_inside_a_shadowed_list_does_not_reach_the_map() {
    let map = clean_list_over(json!([[{"token_hint": "fixture-sensitive-marker"}]]));
    assert_eq!(readings(&map, "extensions").len(), 2, "both layers named");
    assert!(
        !format!("{map:?}").contains("fixture-sensitive-marker"),
        "a sensitive value inside a shadowed list is not kept"
    );
}

#[test]
fn an_unparsed_version_and_an_uncovered_one_have_different_notes() {
    let (_, unparsed) = model_read_with("not-a-version");
    let (_, uncovered) = model_read_with("1.0.0");
    assert_ne!(
        unparsed.note, uncovered.note,
        "a reader is told which of the two it is"
    );
}
