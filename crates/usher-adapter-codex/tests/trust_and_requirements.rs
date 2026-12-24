//! Story 1.10 part B with 1.7 part B: codex trust, project skills and what a requirement
//! or a merged table hides from `config/read`. Pure replies, public API.

use std::path::Path;

use serde_json::{Value, json};
use usher_adapter_codex::{map_config_read, map_config_read_required, project_skills, read_trust};
use usher_core::{ReadingStatus, SettingsMap, TrustState};
use usher_knowledge::KnowledgeFile;

const VERSION: &str = "0.160.1";
const ROOT: &str = "/work/fixture-repo";

fn knowledge() -> KnowledgeFile {
    let keys = [
        "approval_policy",
        "approvals_reviewer",
        "sandbox_mode",
        "web_search",
        "model",
        "features.guardianv2",
        "features.code_mode",
        "features.multi_agent_v2",
        "features.network_proxy",
        "features.sleep_tool",
        "model_providers.fixture.name",
        "project_doc_fallback_filenames",
        "mcp_servers.fixture.enabled",
    ];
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
    KnowledgeFile::parse(&text).expect("the fixture knowledge parses")
}

fn user() -> Value {
    json!({"type": "user", "file": "/home/fixture/.codex/config.toml"})
}

fn project() -> Value {
    json!({"type": "project", "dotCodexFolder": "/work/fixture-repo/.codex"})
}

/// A reply of one user layer whose every leaf, list elements included, has its origin.
fn one_layer(config: Value) -> Value {
    fn leaves(prefix: &str, value: &Value, out: &mut serde_json::Map<String, Value>) {
        let join = |name: &str| match prefix {
            "" => name.to_string(),
            _ => format!("{prefix}.{name}"),
        };
        match value {
            Value::Object(map) => map.iter().for_each(|(k, v)| leaves(&join(k), v, out)),
            Value::Array(items) => items
                .iter()
                .enumerate()
                .for_each(|(i, v)| leaves(&join(&i.to_string()), v, out)),
            _ => {
                out.insert(prefix.to_string(), json!({"name": user()}));
            }
        }
    }
    let mut origins = serde_json::Map::new();
    leaves("", &config, &mut origins);
    json!({"config": config, "origins": origins, "layers": [{"name": user(), "config": config}]})
}

fn mapped(reply: &Value, requirements: Option<&Value>) -> SettingsMap {
    map_config_read_required(&knowledge(), VERSION, reply, requirements).expect("a map")
}

fn status(map: &SettingsMap, key: &str, layer: &str) -> ReadingStatus {
    let found: Vec<_> = map
        .readings
        .iter()
        .filter(|r| r.key == key && r.layer == layer)
        .collect();
    assert_eq!(found.len(), 1, "one {layer} reading of {key}");
    found[0].status
}

fn limited() -> Value {
    one_layer(json!({
        "approval_policy": "never",
        "approvals_reviewer": "user",
        "sandbox_mode": "danger-full-access",
        "web_search": "live",
        "features": {"guardianv2": false, "code_mode": true},
        "model": "scratch-model",
    }))
}

const LIMITABLE: [&str; 6] = [
    "approval_policy",
    "approvals_reviewer",
    "sandbox_mode",
    "web_search",
    "features.guardianv2",
    "features.code_mode",
];

#[test]
fn a_requirement_that_limits_a_value_leaves_it_not_decided() {
    let requirements = json!({"requirements": {
        "allowedApprovalPolicies": ["on-request"],
        "allowedApprovalsReviewers": ["auto_review"],
        "allowedSandboxModes": ["read-only"],
        "allowedWebSearchModes": ["cached"],
        "featureRequirements": {"code_mode": false},
    }});
    let map = mapped(&limited(), Some(&requirements));
    for key in LIMITABLE {
        assert_eq!(
            status(&map, key, "user"),
            ReadingStatus::NotDecided,
            "{key}"
        );
    }
    assert_eq!(status(&map, "model", "user"), ReadingStatus::InEffect);
}

#[test]
fn a_failed_requirements_read_leaves_the_limitable_keys_not_decided() {
    let map = mapped(&limited(), None);
    for key in LIMITABLE {
        assert_eq!(
            status(&map, key, "user"),
            ReadingStatus::NotDecided,
            "{key}"
        );
    }
    let provider = one_layer(json!({"model_providers": {"fixture": {"name": "Fixture"}}}));
    assert_eq!(
        status(
            &mapped(&provider, None),
            "model_providers.fixture.name",
            "user"
        ),
        ReadingStatus::NotDecided
    );
    assert_eq!(status(&map, "model", "user"), ReadingStatus::InEffect);
}

#[test]
fn no_requirements_leaves_the_value_in_effect() {
    let map = mapped(&limited(), Some(&json!({"requirements": null})));
    assert_eq!(
        status(&map, "approval_policy", "user"),
        ReadingStatus::InEffect
    );
}

#[test]
fn a_key_under_a_required_model_provider_is_not_decided() {
    let reply = one_layer(json!({"model_providers": {"fixture": {"name": "Fixture"}}}));
    let requirements =
        json!({"requirements": {"modelProviders": {"fixture": {"name": "Fixture"}}}});
    let map = mapped(&reply, Some(&requirements));
    assert_eq!(
        status(&map, "model_providers.fixture.name", "user"),
        ReadingStatus::NotDecided
    );
}

#[test]
fn a_list_without_element_origins_is_not_credited_to_a_layer() {
    let mut reply = one_layer(json!({"project_doc_fallback_filenames": ["A.md"]}));
    reply["origins"] = json!({});
    let map = map_config_read(&knowledge(), VERSION, &reply).expect("a map");
    assert_eq!(
        status(&map, "project_doc_fallback_filenames", "user"),
        ReadingStatus::NotDecided
    );
}

#[test]
fn a_switch_codex_keeps_under_a_higher_table_is_not_called_shadowed() {
    for feature in ["code_mode", "multi_agent_v2", "network_proxy", "sleep_tool"] {
        let table = json!({"features": {feature: {"option": true}}});
        let mut origins = serde_json::Map::new();
        origins.insert(
            format!("features.{feature}.enabled"),
            json!({"name": user()}),
        );
        origins.insert(
            format!("features.{feature}.option"),
            json!({"name": project()}),
        );
        if feature == "network_proxy" {
            origins.insert(format!("features.{feature}"), json!({"name": user()}));
        }
        let reply = json!({
            "config": {"features": {feature: {"enabled": true, "option": true}}},
            "origins": origins,
            "layers": [
                {"name": project(), "config": table},
                {"name": user(), "config": {"features": {feature: true}}},
            ],
        });
        let map = map_config_read(&knowledge(), VERSION, &reply).expect("a map");
        assert_eq!(
            status(&map, &format!("features.{feature}"), "user"),
            ReadingStatus::NotDecided,
            "{feature}"
        );
    }
}

/// A reply whose user layer records `record` for the root.
fn recorded(record: Value) -> Value {
    one_layer(json!({"projects": {ROOT: record}}))
}

fn state(reply: &Value) -> Option<TrustState> {
    let embedded = KnowledgeFile::embedded().expect("embedded");
    read_trust(&embedded, VERSION, reply, Path::new(ROOT)).map(|t| t.state)
}

#[test]
fn codex_trust_reads_the_trust_level_and_nothing_else() {
    let reply = recorded(json!({"trust_level": "trusted", "other": "fixture-other-field"}));
    assert_eq!(state(&reply), Some(TrustState::Trusted));
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let trust = read_trust(&embedded, VERSION, &reply, Path::new(ROOT));
    assert!(!format!("{trust:?}").contains("fixture-other-field"));
    assert_eq!(
        state(&recorded(json!({"trust_level": "untrusted"}))),
        Some(TrustState::NotTrusted)
    );
    assert_eq!(state(&recorded(json!({}))), Some(TrustState::NotRecorded));
    assert_eq!(state(&one_layer(json!({}))), Some(TrustState::NotRecorded));
}

#[test]
fn a_trusted_record_with_a_disabled_project_layer_is_not_confirmed() {
    let mut reply = recorded(json!({"trust_level": "trusted"}));
    reply["layers"].as_array_mut().expect("layers").insert(
        0,
        json!({"name": project(), "config": {}, "disabledReason": "untrusted"}),
    );
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let trust = read_trust(&embedded, VERSION, &reply, Path::new(ROOT)).expect("a reading");
    assert_eq!(trust.state, TrustState::NotChecked);
    assert!(trust.note.is_some(), "not checked says why");
}

#[test]
fn a_repository_cannot_vouch_for_itself() {
    let record = json!({"projects": {ROOT: {"trust_level": "trusted"}}});
    let reply = json!({
        "config": record,
        "origins": {},
        "layers": [
            {"name": project(), "config": record},
            {"name": user(), "config": {}},
        ],
    });
    assert_eq!(state(&reply), Some(TrustState::NotChecked));
}

#[test]
fn a_record_in_the_system_layer_counts_and_names_that_file() {
    let record = json!({"projects": {ROOT: {"trust_level": "trusted"}}});
    let reply = json!({
        "config": record,
        "origins": {},
        "layers": [
            {"name": user(), "config": {}},
            {"name": {"type": "system", "file": "/etc/codex/config.toml"}, "config": record},
        ],
    });
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let trust = read_trust(&embedded, VERSION, &reply, Path::new(ROOT)).expect("a reading");
    assert_eq!(trust.state, TrustState::Trusted);
    assert_eq!(trust.source_path, Path::new("/etc/codex/config.toml"));
}

#[test]
fn both_trust_records_are_named_in_harness_knowledge() {
    let embedded = KnowledgeFile::embedded().expect("embedded");
    for (id, key) in [
        ("claude-code.trust-key", "hasTrustDialogAccepted"),
        ("codex.trust-key", "trust_level"),
    ] {
        let item = embedded.items().iter().find(|i| i.id() == id);
        assert_eq!(
            item.map(|i| i.keys().to_vec()),
            Some(vec![key.to_string()]),
            "{id}"
        );
    }
}

#[test]
fn only_the_repository_skills_are_reported_and_without_their_text() {
    let skill = |name: &str, path: &str, scope: &str| {
        json!({"name": name, "path": path, "scope": scope, "enabled": true,
               "description": "fixture-skill-text"})
    };
    let result = json!({"data": [{"cwd": ROOT, "errors": [], "skills": [
        skill("a", "/work/fixture-repo/.agents/skills/a/SKILL.md", "repo"),
        skill("b", "/work/fixture-repo/.codex/skills/b/SKILL.md", "repo"),
        skill("c", "/home/fixture/.codex/skills/c/SKILL.md", "user"),
        skill("x", "/work/fixture-repo-other/.agents/skills/x/SKILL.md", "repo"),
    ]}]});
    let found = project_skills(&result, Path::new(ROOT));
    let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert!(!format!("{found:?}").contains("fixture-skill-text"));
}

fn trust_of(reply: &Value) -> usher_core::TrustReading {
    let embedded = KnowledgeFile::embedded().expect("embedded");
    read_trust(&embedded, VERSION, reply, Path::new(ROOT)).expect("a reading")
}

/// A reply of these two layers, highest first.
fn two_layers(high: (Value, Value), low: (Value, Value)) -> Value {
    json!({"config": {}, "origins": {}, "layers": [
        {"name": high.0, "config": high.1},
        {"name": low.0, "config": low.1},
    ]})
}

#[test]
fn the_higher_of_two_non_project_records_decides() {
    let record = |level: &str| json!({"projects": {ROOT: {"trust_level": level}}});
    let system = json!({"type": "system", "file": "/etc/codex/config.toml"});
    let trust = trust_of(&two_layers(
        (user(), record("untrusted")),
        (system, record("trusted")),
    ));
    assert_eq!(trust.state, TrustState::NotTrusted);
    assert_eq!(
        trust.source_path,
        Path::new("/home/fixture/.codex/config.toml")
    );
}

#[test]
fn a_record_in_a_managed_layer_counts_and_names_its_source() {
    let record = json!({"projects": {ROOT: {"trust_level": "trusted"}}});
    let managed = json!({"type": "mdm", "domain": "com.example.codex", "key": "config"});
    let trust = trust_of(&two_layers((managed, record), (user(), json!({}))));
    assert_eq!(trust.state, TrustState::Trusted);
    assert_eq!(trust.source_path, Path::new("com.example.codex:config"));
}

#[test]
fn a_layer_type_usher_does_not_know_cannot_vouch() {
    let record = json!({"projects": {ROOT: {"trust_level": "trusted"}}});
    let unknown = json!({"type": "fixtureFutureLayer"});
    let reply = two_layers((unknown, record), (user(), json!({})));
    assert_eq!(state(&reply), Some(TrustState::NotRecorded));
}

#[test]
fn a_child_directory_layer_does_not_contradict_the_root_record() {
    let record = json!({"projects": {ROOT: {"trust_level": "trusted"}}});
    let child = json!({"type": "project", "dotCodexFolder": "/work/fixture-repo/sub/.codex"});
    let reply = json!({"config": {}, "origins": {}, "layers": [
        {"name": child, "config": {}, "disabledReason": "untrusted"},
        {"name": project(), "config": {}},
        {"name": user(), "config": record},
    ]});
    assert_eq!(state(&reply), Some(TrustState::Trusted));
}

#[cfg(unix)]
#[test]
fn a_linked_root_is_not_read_as_trusted_over_its_real_path() {
    let scratch = usher_testkit::ScratchHome::new().expect("scratch");
    let real = std::fs::canonicalize(scratch.root())
        .expect("root")
        .join("real");
    let link = real.with_file_name("link");
    std::fs::create_dir_all(&real).expect("dir");
    std::os::unix::fs::symlink(&real, &link).expect("link");
    let reply = one_layer(json!({"projects": {
        link.to_str().expect("utf-8"): {"trust_level": "trusted"},
        real.to_str().expect("utf-8"): {"trust_level": "untrusted"},
    }}));
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let trust = read_trust(&embedded, VERSION, &reply, &link).expect("a reading");
    assert_ne!(trust.state, TrustState::Trusted);
}

#[test]
fn a_server_switch_is_not_decided_even_without_requirements() {
    let reply = one_layer(json!({"mcp_servers": {"fixture": {"enabled": true}}}));
    let map = mapped(&reply, Some(&json!({"requirements": null})));
    assert_eq!(
        status(&map, "mcp_servers.fixture.enabled", "user"),
        ReadingStatus::NotDecided
    );
}

#[test]
fn a_requirements_reply_without_the_field_is_a_failed_read() {
    let map = mapped(&limited(), Some(&json!({})));
    assert_eq!(
        status(&map, "approval_policy", "user"),
        ReadingStatus::NotDecided
    );
}

#[test]
fn a_linked_worktree_with_no_record_is_not_checked() {
    let scratch = usher_testkit::ScratchHome::new().expect("scratch");
    let root = scratch.root().join("tree");
    std::fs::create_dir_all(&root).expect("dir");
    std::fs::write(
        root.join(".git"),
        "gitdir: /work/main/.git/worktrees/tree\n",
    )
    .expect("file");
    let embedded = KnowledgeFile::embedded().expect("embedded");
    let trust = read_trust(&embedded, VERSION, &one_layer(json!({})), &root).expect("a reading");
    assert_eq!(trust.state, TrustState::NotChecked);
    assert!(trust.note.is_some(), "not checked says why");
}

#[test]
fn an_untrusted_record_with_an_enabled_project_layer_is_not_confirmed() {
    let record = json!({"projects": {ROOT: {"trust_level": "untrusted"}}});
    let reply = two_layers((project(), json!({})), (user(), record));
    assert_eq!(state(&reply), Some(TrustState::NotChecked));
}
