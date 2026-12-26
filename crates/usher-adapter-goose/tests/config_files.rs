//! Story 1.11: goose's settings map rebuilt from its config files and the environment.
//! Every file and variable here is made up and lives in a scratch home. Public API.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde_json::{Value, json};
use usher_adapter_goose::{GooseEnvironment, HARNESS, map_goose};
use usher_core::{NotObserved, ReadingMethod, ReadingStatus, SettingsMap};
use usher_knowledge::KnowledgeFile;
use usher_testkit::ScratchHome;

use ReadingStatus::{InEffect, OverriddenByEnvironment, Shadowed, ValueNotRead};

const VERSION: &str = "1.57.0";

type Row = (&'static str, ReadingStatus, Option<Value>);

fn knowledge() -> KnowledgeFile {
    let keys = [
        ("fx-turns", "GOOSE_MAX_TURNS", false),
        ("fx-mode", "GOOSE_MODE", false),
        ("fx-active", "active_provider", false),
        ("fx-model-a", "providers.fx-a.model", false),
        ("fx-model-b", "providers.fx-b.model", false),
        ("fx-enabled", "extensions.fx-one.enabled", false),
        ("fx-type", "extensions.fx-one.type", false),
        ("fx-table-a", "fx_table.a", false),
        ("fx-table-b", "fx_table.b", false),
        ("fx-sensitive", "fx_sensitive", true),
        // Listed on purpose: `env`, `envs` and `headers` entries stay name only anyway.
        ("fx-env", "extensions.fx-one.env.FX_TOKEN", false),
        ("fx-envs", "extensions.fx-one.envs.FX_TOKEN", false),
        (
            "fx-header",
            "extensions.fx-one.headers.Authorization",
            false,
        ),
        ("fx-built-in-type", "extensions.developer.type", false),
        ("fx-built-in-enabled", "extensions.developer.enabled", false),
    ];
    let mut text = String::from("schema_version = 6\nsequence = 30\n");
    for (id, key, sensitive) in keys {
        text.push_str(&format!(
            r#"
[[item]]
id = "goose.{id}"
harness = "goose"
layer = "fast"
class = "settings-keys"
versions = ">=1.57.0, <2.0.0"
summary = "A fixture key."
reference = {{ kind = "vendor-docs", locator = "https://example.test/docs/{id}" }}
last_verified = 2026-11-20
settings_key = {{ key = "{key}", merge = "scalar", sensitive = {sensitive}, scopes = ["any"] }}
"#
        ));
    }
    KnowledgeFile::parse(&text).expect("the fixture knowledge parses")
}

/// A scratch home with a system file, additional files and a user file.
struct Fixture {
    scratch: ScratchHome,
    environment: GooseEnvironment,
}

impl Fixture {
    fn new() -> Self {
        let scratch = ScratchHome::new().expect("a scratch home");
        let mut environment = GooseEnvironment {
            system_file: scratch.root().join("etc-goose/config.yaml"),
            ..GooseEnvironment::default()
        };
        environment
            .variables
            .insert("HOME".to_string(), text(scratch.home()));
        Fixture {
            scratch,
            environment,
        }
    }

    fn set(&mut self, name: &str, value: &str) {
        self.environment
            .variables
            .insert(name.to_string(), value.to_string());
    }

    fn user_file(&self) -> PathBuf {
        self.scratch.home().join(".config/goose/config.yaml")
    }

    fn system(&self, yaml: &str) {
        write(&self.environment.system_file, yaml);
    }

    fn user(&self, yaml: &str) {
        write(&self.user_file(), yaml);
    }

    /// Writes additional files and names them, in order, in the variable goose reads.
    fn additional(&mut self, files: &[(&str, &str)]) -> Vec<PathBuf> {
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(name, yaml)| {
                let path = self.scratch.root().join(name);
                write(&path, yaml);
                path
            })
            .collect();
        let joined: Vec<String> = paths.iter().map(|path| text(path)).collect();
        self.set("GOOSE_ADDITIONAL_CONFIG_FILES", &joined.join(":"));
        paths
    }

    fn map(&self) -> SettingsMap {
        map_goose(&knowledge(), VERSION, &self.environment).expect("the environment maps")
    }
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the folder");
    fs::write(path, content).expect("the file");
}

fn text(path: &Path) -> String {
    path.to_str().expect("a UTF-8 scratch path").to_string()
}

/// The readings of one key in the order the map lists them: highest layer first.
fn rows(map: &SettingsMap, key: &str) -> Vec<Row> {
    map.readings
        .iter()
        .filter(|reading| reading.key == key)
        .map(|reading| {
            let layer = match reading.layer.as_str() {
                "environment" => "environment",
                "user" => "user",
                "additional" => "additional",
                "system" => "system",
                _ => "an unknown layer",
            };
            (layer, reading.status, reading.value.clone())
        })
        .collect()
}

fn sources(map: &SettingsMap, key: &str) -> Vec<PathBuf> {
    map.readings
        .iter()
        .filter(|reading| reading.key == key)
        .map(|reading| reading.source_path.clone())
        .collect()
}

fn notes<'a>(map: &'a SettingsMap, key: &str, layer: &str) -> Vec<Option<&'a str>> {
    map.readings
        .iter()
        .filter(|reading| reading.key == key && reading.layer == layer)
        .map(|reading| reading.note.as_deref())
        .collect()
}

/// What an environment row says: which variable set it, and that its value is withheld.
fn present(variable: &str) -> String {
    format!("{variable} present; its value is not shown")
}

fn unread_files(map: &SettingsMap) -> Vec<(String, PathBuf, String)> {
    map.not_observed
        .iter()
        .filter_map(|item| match item {
            NotObserved::FileNotRead {
                layer,
                path,
                reason,
            } => Some((layer.clone(), path.clone(), reason.clone())),
            _ => None,
        })
        .collect()
}

fn assert_never_shown(map: &SettingsMap, made_up: &[&str]) {
    let shown = format!("{map:?}");
    for value in made_up {
        assert!(!shown.contains(value), "the map shows {value}");
    }
}

#[test]
fn files_stack_system_then_additional_then_user() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\nactive_provider: from-system\n");
    let added = fixture.additional(&[
        (
            "first.yaml",
            "GOOSE_MAX_TURNS: 2\nactive_provider: from-first\n",
        ),
        (
            "second.yaml",
            "GOOSE_MAX_TURNS: 3\nactive_provider: from-second\n",
        ),
    ]);
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![
            ("user", InEffect, Some(json!(4))),
            ("additional", Shadowed, Some(json!(3))),
            ("additional", Shadowed, Some(json!(2))),
            ("system", Shadowed, Some(json!(1))),
        ],
        "the user file beats the additional files, which beat the system file"
    );
    assert_eq!(
        sources(&map, "GOOSE_MAX_TURNS"),
        vec![
            fixture.user_file(),
            added[1].clone(),
            added[0].clone(),
            fixture.environment.system_file.clone(),
        ],
        "each reading names its file, a later additional file above an earlier one"
    );
    assert_eq!(
        rows(&map, "active_provider"),
        vec![
            ("additional", InEffect, Some(json!("from-second"))),
            ("additional", Shadowed, Some(json!("from-first"))),
            ("system", Shadowed, Some(json!("from-system"))),
        ],
        "the last additional file wins when the user file is silent"
    );
    assert!(
        map.readings
            .iter()
            .all(|reading| reading.method == ReadingMethod::Rebuilt),
        "every reading is marked rebuilt"
    );
    assert_eq!(map.harness, HARNESS);
    assert_eq!(map.harness_version.as_deref(), Some(VERSION));
    assert!(
        map.not_observed.contains(&NotObserved::CommandLine),
        "flags and in-session commands are named as not observed"
    );
}

#[test]
fn an_environment_variable_beats_every_file() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    fixture.set("GOOSE_MAX_TURNS", "25");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![
            ("environment", InEffect, None),
            ("user", OverriddenByEnvironment, Some(json!(4))),
            ("system", OverriddenByEnvironment, Some(json!(1))),
        ],
        "the variable is in effect without its value; each file value stays declared"
    );
    assert_eq!(
        notes(&map, "GOOSE_MAX_TURNS", "environment"),
        vec![Some(present("GOOSE_MAX_TURNS").as_str())],
        "the row names the variable that set it"
    );
    assert!(
        map.readings
            .iter()
            .all(|reading| reading.method == ReadingMethod::Rebuilt),
        "environment readings are marked rebuilt too"
    );
}

#[test]
fn a_lower_case_key_is_overridden_by_its_upper_case_variable() {
    let mut fixture = Fixture::new();
    fixture.user("fx_sensitive: made-up-file\nactive_provider: from-file\n");
    fixture.set("ACTIVE_PROVIDER", "made-up-from-environment");
    fixture.set("FX_SENSITIVE", "made-up-variable");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "active_provider"),
        vec![
            ("environment", InEffect, None),
            ("user", OverriddenByEnvironment, Some(json!("from-file"))),
        ],
        "goose looks a key up by its upper-cased name before the files"
    );
    assert_eq!(
        notes(&map, "active_provider", "environment"),
        vec![Some(present("ACTIVE_PROVIDER").as_str())],
        "the row names the variable that set it"
    );
    assert_eq!(
        rows(&map, "fx_sensitive"),
        vec![
            ("environment", InEffect, None),
            ("user", OverriddenByEnvironment, None),
        ],
        "a sensitive key shows no value from either place"
    );
    assert_never_shown(
        &map,
        &[
            "made-up-file",
            "made-up-variable",
            "made-up-from-environment",
        ],
    );
}

#[test]
fn the_provider_variable_overrides_the_active_provider() {
    let mut fixture = Fixture::new();
    fixture.user("active_provider: fx-a\n");
    fixture.set("GOOSE_PROVIDER", "fx-b");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "active_provider"),
        vec![
            ("environment", InEffect, None),
            ("user", OverriddenByEnvironment, Some(json!("fx-a"))),
        ],
        "GOOSE_PROVIDER decides the active_provider setting"
    );
    assert_eq!(
        notes(&map, "active_provider", "environment"),
        vec![Some(present("GOOSE_PROVIDER").as_str())],
        "the row names the variable that set it"
    );

    // goose reads GOOSE_PROVIDER before it looks up `active_provider` at all
    // (crates/goose/src/config/providers.rs, `get_active_provider`, at 250d77de).
    fixture.set("ACTIVE_PROVIDER", "fx-c");
    let map = fixture.map();
    let deciding: Vec<Option<&str>> = map
        .readings
        .iter()
        .filter(|reading| reading.key == "active_provider" && reading.status == InEffect)
        .map(|reading| reading.note.as_deref())
        .collect();
    assert_eq!(
        deciding,
        vec![Some(present("GOOSE_PROVIDER").as_str())],
        "GOOSE_PROVIDER wins over ACTIVE_PROVIDER"
    );
}

#[test]
fn the_model_variable_overrides_only_the_active_providers_model() {
    let mut fixture = Fixture::new();
    fixture.user(
        "active_provider: fx-a\nproviders:\n  fx-a:\n    model: model-a\n  fx-b:\n    model: model-b\n",
    );
    fixture.set("GOOSE_MODEL", "model-from-environment");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "providers.fx-a.model"),
        vec![
            ("environment", InEffect, None),
            ("user", OverriddenByEnvironment, Some(json!("model-a"))),
        ],
        "GOOSE_MODEL wins over the active provider's model"
    );
    assert_eq!(
        notes(&map, "providers.fx-a.model", "environment"),
        vec![Some(present("GOOSE_MODEL").as_str())],
        "the row names the variable that set it"
    );
    assert_eq!(
        rows(&map, "providers.fx-b.model"),
        vec![("user", InEffect, Some(json!("model-b")))],
        "another provider's model is left alone"
    );
}

#[test]
fn a_provider_chosen_by_variable_shows_in_no_row() {
    for variable in ["GOOSE_PROVIDER", "ACTIVE_PROVIDER"] {
        let mut fixture = Fixture::new();
        fixture.user(
            "active_provider: fx-a\nproviders:\n  fx-a:\n    model: model-a\n  fx-b:\n    model: model-b\n",
        );
        fixture.set(variable, "fx-b");
        fixture.set("GOOSE_MODEL", "made-up-model");
        let map = fixture.map();

        assert_eq!(
            rows(&map, "GOOSE_MODEL"),
            vec![("environment", InEffect, None)],
            "GOOSE_MODEL sits at its own name, not under the chosen provider"
        );
        let note = UNSETTLED.to_string();
        for (key, model) in [
            ("providers.fx-a.model", "model-a"),
            ("providers.fx-b.model", "model-b"),
        ] {
            assert_eq!(
                rows(&map, key),
                vec![("user", ReadingStatus::NotDecided, Some(json!(model)))],
                "{key} gives no hint of what {variable} holds"
            );
            assert_eq!(notes(&map, key, "user"), vec![Some(note.as_str())]);
        }
        assert_never_shown(&map, &["made-up-model"]);
    }
}

#[test]
fn extensions_and_providers_merge_per_entry_and_field() {
    let fixture = Fixture::new();
    fixture.system(
        "extensions:\n  fx-one:\n    enabled: false\n    type: stdio\n    envs:\n      FX_LOW: made-up-low\n  fx-two:\n    enabled: true\nproviders:\n  fx-a:\n    model: model-a\n",
    );
    fixture.user(
        "extensions:\n  fx-one:\n    enabled: true\n    envs:\n      FX_HIGH: made-up-high\nproviders:\n  fx-b:\n    model: model-b\n",
    );
    let map = fixture.map();

    assert_eq!(
        rows(&map, "extensions.fx-one.enabled"),
        vec![
            ("user", InEffect, Some(json!(true))),
            ("system", Shadowed, Some(json!(false))),
        ],
        "a higher layer overrides the field it sets"
    );
    assert_eq!(
        rows(&map, "extensions.fx-one.type"),
        vec![("system", InEffect, Some(json!("stdio")))],
        "a field the higher layer leaves out is kept"
    );
    assert_eq!(
        rows(&map, "extensions.fx-two.enabled"),
        vec![("system", ValueNotRead, None)],
        "an entry only the lower layer has is kept"
    );
    assert_eq!(
        rows(&map, "providers.fx-a.model"),
        vec![("system", InEffect, Some(json!("model-a")))],
        "providers merge per entry"
    );
    assert_eq!(
        rows(&map, "providers.fx-b.model"),
        vec![("user", InEffect, Some(json!("model-b")))],
        "providers merge per entry"
    );
    assert_eq!(
        rows(&map, "extensions.fx-one.envs.FX_LOW"),
        vec![("system", Shadowed, None)],
        "a field inside an entry is replaced whole"
    );
    assert_eq!(
        rows(&map, "extensions.fx-one.envs.FX_HIGH"),
        vec![("user", ValueNotRead, None)],
        "an extension's envs show by name only"
    );
    assert_never_shown(&map, &["made-up-low", "made-up-high"]);
}

#[test]
fn other_top_level_keys_are_replaced_whole() {
    let fixture = Fixture::new();
    fixture.system("fx_table:\n  a: 1\n  b: 2\n");
    fixture.user("fx_table:\n  a: 9\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "fx_table.a"),
        vec![
            ("user", InEffect, Some(json!(9))),
            ("system", Shadowed, Some(json!(1))),
        ],
        "the higher table's key is in effect"
    );
    assert_eq!(
        rows(&map, "fx_table.b"),
        vec![("system", Shadowed, Some(json!(2)))],
        "a key the higher table leaves out is gone, not merged"
    );
}

#[test]
fn unlisted_keys_env_and_headers_show_by_name_only() {
    let fixture = Fixture::new();
    fixture.user(
        "fx_unlisted: made-up-unlisted\nfx_sensitive: made-up-sensitive\nfx_names: [made-up-item]\nfx_maps:\n  - name: made-up-in-a-map\nextensions:\n  fx-one:\n    args: [made-up-arg]\n    cmd: [made-up-command]\n    env:\n      FX_TOKEN: made-up-env-entry\n    envs:\n      FX_TOKEN: made-up-envs-entry\n    headers:\n      Authorization: made-up-header\n",
    );
    let map = fixture.map();

    for key in [
        "fx_unlisted",
        "fx_sensitive",
        "fx_names",
        "fx_maps",
        "extensions.fx-one.args",
        "extensions.fx-one.cmd",
        "extensions.fx-one.env.FX_TOKEN",
        "extensions.fx-one.envs.FX_TOKEN",
        "extensions.fx-one.headers.Authorization",
    ] {
        assert_eq!(
            rows(&map, key),
            vec![("user", ValueNotRead, None)],
            "{key} is reported by name only"
        );
    }
    assert_never_shown(
        &map,
        &[
            "made-up-unlisted",
            "made-up-sensitive",
            "made-up-item",
            "made-up-in-a-map",
            "made-up-arg",
            "made-up-command",
            "made-up-env-entry",
            "made-up-envs-entry",
            "made-up-header",
        ],
    );
}

#[test]
fn a_key_shown_by_name_only_says_knowledge_does_not_list_it() {
    let fixture = Fixture::new();
    fixture.system("fx_unlisted: made-up-low\n");
    fixture.user(
        "fx_unlisted: made-up-high\nextensions:\n  fx-one:\n    timeout: 300\n    envs:\n      FX_OTHER: made-up-token\n",
    );
    let map = fixture.map();

    for (key, readings) in [
        ("fx_unlisted", 2),
        ("extensions.fx-one.timeout", 1),
        ("extensions.fx-one.envs.FX_OTHER", 1),
    ] {
        let notes: Vec<Option<&str>> = map
            .readings
            .iter()
            .filter(|reading| reading.key == key)
            .map(|reading| reading.note.as_deref())
            .collect();
        assert_eq!(
            notes,
            vec![Some("value not read: usher's knowledge does not list this key"); readings],
            "{key} says why it has no value, so nobody takes it for unset"
        );
    }
    assert_never_shown(&map, &["made-up-low", "made-up-high", "made-up-token"]);
}

#[test]
fn variables_and_secret_files_give_up_no_value() {
    let mut fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    write(
        &fixture.user_file().with_file_name("secrets.yaml"),
        "FX_STORED_KEY: made-up-stored\n",
    );
    fixture.set("GOOSE_UNLISTED_SETTING", "made-up-goose-variable");
    fixture.set("OPENAI_API_KEY", "made-up-provider-key");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_UNLISTED_SETTING"),
        vec![("environment", InEffect, None)],
        "a goose variable outside the list is reported by name only"
    );
    assert_eq!(
        notes(&map, "GOOSE_UNLISTED_SETTING", "environment"),
        vec![Some(present("GOOSE_UNLISTED_SETTING").as_str())],
        "the row says the variable is present, so nobody takes it for unset"
    );
    assert!(
        rows(&map, "FX_STORED_KEY").is_empty(),
        "secrets.yaml is never a layer"
    );
    assert_never_shown(
        &map,
        &[
            "made-up-stored",
            "made-up-goose-variable",
            "made-up-provider-key",
        ],
    );
}

#[test]
fn an_absolute_path_root_moves_the_user_file() {
    let mut fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 1\n");
    let root = fixture.scratch.goose_path_root().to_path_buf();
    write(&root.join("config/config.yaml"), "GOOSE_MAX_TURNS: 7\n");
    fixture.set("GOOSE_PATH_ROOT", &text(&root));
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![("user", InEffect, Some(json!(7)))],
        "the user file is read from under an absolute GOOSE_PATH_ROOT"
    );
    assert_eq!(
        sources(&map, "GOOSE_MAX_TURNS"),
        vec![root.join("config/config.yaml")],
        "the reading names the file under the root"
    );
}

#[test]
fn a_relative_path_root_is_ignored() {
    let mut fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 1\n");
    fixture.set("GOOSE_PATH_ROOT", "relative/root");
    let map = fixture.map();

    assert_eq!(
        sources(&map, "GOOSE_MAX_TURNS"),
        vec![fixture.user_file()],
        "goose uses GOOSE_PATH_ROOT only when it is absolute"
    );
}

#[test]
fn xdg_config_home_moves_the_user_file_only_when_absolute() {
    // goose picks its config folder with etcetera's `choose_app_strategy`, which is XDG
    // on macOS too (crates/goose/src/config/paths.rs at 250d77de, etcetera 0.11.0).
    let mut fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 1\n");
    let xdg = fixture.scratch.root().join("xdg");
    write(&xdg.join("goose/config.yaml"), "GOOSE_MAX_TURNS: 8\n");
    fixture.set("XDG_CONFIG_HOME", &text(&xdg));
    assert_eq!(
        sources(&fixture.map(), "GOOSE_MAX_TURNS"),
        vec![xdg.join("goose/config.yaml")],
        "an absolute XDG_CONFIG_HOME moves the user file"
    );

    fixture.set("XDG_CONFIG_HOME", "relative/xdg");
    assert_eq!(
        sources(&fixture.map(), "GOOSE_MAX_TURNS"),
        vec![fixture.user_file()],
        "a relative XDG_CONFIG_HOME is ignored"
    );
}

#[test]
fn a_malformed_file_is_skipped_and_named_and_the_rest_is_mapped() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    let added = fixture.additional(&[
        ("broken.yaml", "key: [made-up-broken\n"),
        ("list.yaml", "- made-up-listed\n"),
    ]);
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![
            ("user", InEffect, Some(json!(4))),
            ("system", Shadowed, Some(json!(1))),
        ],
        "goose skips a malformed file and keeps the others"
    );
    let mut unread: Vec<PathBuf> = unread_files(&map).into_iter().map(|file| file.1).collect();
    unread.sort();
    let mut skipped = added.clone();
    skipped.sort();
    assert_eq!(unread, skipped, "each skipped file is named");
    assert_never_shown(&map, &["made-up-broken", "made-up-listed"]);
}

#[test]
fn the_mode_default_is_listed_as_not_observed() {
    let fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let map = fixture.map();
    assert!(
        rows(&map, "GOOSE_MODE").is_empty(),
        "no reading states a mode nothing set"
    );
    let mode_default = NotObserved::DefaultNotRead("GOOSE_MODE".to_string());
    assert!(
        map.not_observed.contains(&mode_default),
        "the unset mode is listed as not observed"
    );

    fixture.user("GOOSE_MODE: approve\n");
    let map = fixture.map();
    assert_eq!(
        rows(&map, "GOOSE_MODE"),
        vec![("user", InEffect, Some(json!("approve")))]
    );
    assert!(
        !map.not_observed.contains(&mode_default),
        "a set mode does not depend on the default"
    );
}

#[test]
fn built_in_extension_entries_are_listed_as_not_observed() {
    let fixture = Fixture::new();
    let built_in = NotObserved::DefaultNotRead("extensions".to_string());
    assert!(
        fixture.map().not_observed.contains(&built_in),
        "goose adds its own extension entries, so an empty list is not the whole list"
    );

    fixture.user("extensions:\n  fx-one:\n    enabled: true\n");
    assert!(
        fixture.map().not_observed.contains(&built_in),
        "entries from a file do not make the list whole"
    );
}

#[test]
fn a_version_knowledge_does_not_cover_shows_no_value() {
    let fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let map = map_goose(&knowledge(), "0.9.0", &fixture.environment).expect("the environment maps");

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![("user", ValueNotRead, None)],
        "no key is readable for a version the knowledge does not cover"
    );
}

#[test]
fn a_mode_set_by_variable_does_not_depend_on_the_default() {
    let mut fixture = Fixture::new();
    fixture.set("GOOSE_MODE", "approve");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MODE"),
        vec![("environment", InEffect, None)],
        "the variable sets the mode"
    );
    assert!(
        !map.not_observed
            .contains(&NotObserved::DefaultNotRead("GOOSE_MODE".to_string())),
        "a mode set by variable does not depend on the default"
    );
}

#[test]
fn no_environment_value_appears_anywhere() {
    let mut fixture = Fixture::new();
    fixture.user(
        "GOOSE_MAX_TURNS: 4\nGOOSE_MODE: approve\nactive_provider: fx-a\nfx_unlisted: x\nfx_sensitive: y\n",
    );
    let broken = fixture.additional(&[("broken.yaml", "key: [unclosed\n")]);
    let set = [
        ("GOOSE_MAX_TURNS", "987654321"),
        ("GOOSE_MODE", "made-up-mode"),
        ("GOOSE_PROVIDER", "made-up-provider"),
        ("GOOSE_MODEL", "made-up-model"),
        ("ACTIVE_PROVIDER", "made-up-active"),
        ("FX_UNLISTED", "made-up-unlisted"),
        ("FX_SENSITIVE", "made-up-sensitive"),
        ("GOOSE_UNLISTED_SETTING", "made-up-setting"),
        ("OPENAI_API_KEY", "made-up-key"),
    ];
    for (name, value) in set {
        fixture.set(name, value);
    }
    fixture.set("EDITOR", "made-up-editor");
    let map = fixture.map();

    for key in [
        "GOOSE_MAX_TURNS",
        "GOOSE_MODE",
        "fx_unlisted",
        "fx_sensitive",
        "GOOSE_UNLISTED_SETTING",
    ] {
        assert_eq!(
            rows(&map, key).first(),
            Some(&("environment", InEffect, None)),
            "{key} is set by variable"
        );
    }
    assert_eq!(
        unread_files(&map).len(),
        broken.len(),
        "the broken file is named, so its reason is checked below"
    );
    assert_never_shown(&map, &set.map(|(_, value)| value));
    assert!(
        rows(&map, "EDITOR").is_empty(),
        "a variable unrelated to goose gets no row"
    );
    assert_never_shown(&map, &["made-up-editor"]);

    fixture.environment.variables.remove("HOME");
    let error = map_goose(&knowledge(), VERSION, &fixture.environment)
        .expect_err_or_none("with no HOME there is no user file to name");
    for (_, value) in set {
        assert!(!error.contains(value), "the error shows {value}");
    }
}

/// The error text of a result that has to be an error.
trait ExpectError {
    fn expect_err_or_none(self, why: &str) -> String;
}

impl<T: std::fmt::Debug, E: std::fmt::Debug + std::fmt::Display> ExpectError for Result<T, E> {
    fn expect_err_or_none(self, why: &str) -> String {
        assert!(self.is_err(), "{why}");
        self.map_or_else(|error| format!("{error} {error:?}"), |_| String::new())
    }
}

#[test]
fn a_secrets_file_named_as_an_additional_file_is_not_opened() {
    let mut fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let secrets = fixture.user_file().with_file_name("secrets.yaml");
    write(&secrets, "FX_STORED_KEY: [made-up-stored\n");
    fixture.set("GOOSE_ADDITIONAL_CONFIG_FILES", &text(&secrets));
    let map = fixture.map();

    assert_eq!(
        unread_files(&map),
        vec![(
            "additional".to_string(),
            secrets,
            "is goose's secrets file; not opened".to_string(),
        )],
        "the map names the secrets file and says it was not opened"
    );
    assert!(
        rows(&map, "FX_STORED_KEY").is_empty(),
        "nothing is mapped from the secrets file"
    );
    assert_never_shown(&map, &["made-up-stored"]);
}

#[test]
fn only_the_given_environment_is_used() {
    let fixture = Fixture::new();
    // Cargo sets this for the test process; the environment being mapped does not have it.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    fixture.user("CARGO_PKG_NAME: from-file\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "CARGO_PKG_NAME"),
        vec![("user", ValueNotRead, None)],
        "a variable of usher's own process overrides nothing"
    );
    assert!(
        map.readings
            .iter()
            .all(|reading| reading.layer != "environment"),
        "no row comes from a variable the environment does not hold"
    );
}

#[test]
fn a_missing_additional_file_is_passed_over() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let missing = fixture.scratch.root().join("absent.yaml");
    fixture.set("GOOSE_ADDITIONAL_CONFIG_FILES", &text(&missing));
    let map = fixture.map();

    assert_eq!(
        rows(&map, "GOOSE_MAX_TURNS"),
        vec![
            ("user", InEffect, Some(json!(4))),
            ("system", Shadowed, Some(json!(1))),
        ],
        "the other files are mapped"
    );
    assert!(
        unread_files(&map).is_empty(),
        "goose passes over a file that is not there, without a warning"
    );
}

#[test]
fn a_mapping_under_a_single_value_key_shows_nothing_inside_it() {
    let mut fixture = Fixture::new();
    fixture.additional(&[("list.yaml", "GOOSE_MAX_TURNS:\n  - inner: made-up-listed\n")]);
    fixture.user("GOOSE_MAX_TURNS:\n  inner: made-up-nested\n");
    let map = fixture.map();

    let inside: Vec<_> = map
        .readings
        .iter()
        .filter(|reading| reading.key.starts_with("GOOSE_MAX_TURNS"))
        .collect();
    assert!(!inside.is_empty(), "the key is still reported");
    assert!(
        inside.iter().all(|reading| reading.value.is_none()),
        "a listed single value does not make a table's contents readable"
    );
    assert_never_shown(&map, &["made-up-nested", "made-up-listed"]);
}

/// Every entry under `root` with its size, mode and change time.
fn snapshot(root: &Path) -> Vec<(PathBuf, u64, u32, i64, i64, Option<SystemTime>)> {
    use std::os::unix::fs::MetadataExt;
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            let meta = fs::symlink_metadata(&path).expect("metadata");
            if meta.is_dir() {
                folders.push(path.clone());
            }
            found.push((
                path,
                meta.len(),
                meta.mode(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.modified().ok(),
            ));
        }
    }
    found.sort();
    found
}

#[test]
fn observing_changes_nothing() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    fixture.additional(&[("added.yaml", "GOOSE_MAX_TURNS: 2\n")]);
    fixture.user("GOOSE_MAX_TURNS: 4\n");
    let before = snapshot(fixture.scratch.root());
    let map = fixture.map();

    assert_eq!(rows(&map, "GOOSE_MAX_TURNS").len(), 3, "all files are read");
    assert_eq!(
        snapshot(fixture.scratch.root()),
        before,
        "nothing is created, written or touched"
    );
}

/// What a row says when a file above it was not read.
fn blocked_by(path: &Path) -> String {
    format!(
        "{} was not read and may override this",
        path.to_str().expect("a UTF-8 path")
    )
}

#[test]
fn a_file_goose_reads_and_usher_does_not_leaves_lower_layers_undecided() {
    let deep = format!("fx_deep: {}1{}\n", "[".repeat(20), "]".repeat(20));
    let large = format!("fx_large: {}\n", "a".repeat(1024 * 1024));
    for (name, content) in [
        ("alias.yaml", "fx_one: &a 1\nfx_two: *a\n"),
        ("deep.yaml", deep.as_str()),
        ("large.yaml", large.as_str()),
    ] {
        let mut fixture = Fixture::new();
        fixture.system(
            "GOOSE_MAX_TURNS: 1\nfx_unlisted: made-up-low\nextensions:\n  fx-one:\n    enabled: true\n    envs:\n      FX_TOKEN: made-up-token\n",
        );
        let added = fixture.additional(&[(name, content)]);
        fixture.user("active_provider: fx-a\n");
        fixture.set("GOOSE_MODE", "approve");
        let map = fixture.map();

        for (key, value) in [
            ("GOOSE_MAX_TURNS", json!(1)),
            ("extensions.fx-one.enabled", json!(true)),
        ] {
            assert_eq!(
                rows(&map, key),
                vec![("system", ReadingStatus::NotDecided, Some(value))],
                "{name} may override {key} from below it"
            );
            assert_eq!(
                notes(&map, key, "system"),
                vec![Some(blocked_by(&added[0]).as_str())],
                "the row names the file that was not read"
            );
        }
        for key in ["fx_unlisted", "extensions.fx-one.envs.FX_TOKEN"] {
            assert_eq!(
                rows(&map, key),
                vec![("system", ReadingStatus::NotDecided, None)],
                "{key} stays name only under {name}"
            );
        }
        assert_never_shown(&map, &["made-up-low", "made-up-token"]);
        assert_eq!(
            rows(&map, "active_provider"),
            vec![("user", InEffect, Some(json!("fx-a")))],
            "a layer above {name} is decided"
        );
        assert_eq!(
            rows(&map, "GOOSE_MODE"),
            vec![("environment", InEffect, None)],
            "a variable is decided"
        );
    }
}

#[test]
fn a_relative_path_and_a_refused_secrets_file_block_the_layers_below() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    let secrets = fixture.user_file().with_file_name("secrets.yaml");
    write(&secrets, "FX_STORED_KEY: made-up-stored\n");
    for unread in [PathBuf::from("relative/added.yaml"), secrets] {
        fixture.set("GOOSE_ADDITIONAL_CONFIG_FILES", &text(&unread));
        let map = fixture.map();
        assert_eq!(
            rows(&map, "GOOSE_MAX_TURNS"),
            vec![("system", ReadingStatus::NotDecided, Some(json!(1)))],
            "{} may override the system file",
            unread.display()
        );
    }
}

#[test]
fn a_file_goose_skips_blocks_nothing() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    fixture.additional(&[
        ("broken.yaml", "key: [unclosed\n"),
        ("list.yaml", "- one\n"),
    ]);

    assert_eq!(
        rows(&fixture.map(), "GOOSE_MAX_TURNS"),
        vec![("system", InEffect, Some(json!(1)))],
        "goose skips these too, so the lower value is in effect"
    );
}

#[test]
fn a_secrets_file_outside_the_config_folder_is_refused_without_calling_it_gooses() {
    let mut fixture = Fixture::new();
    let added = fixture.additional(&[("secrets.yaml", "FX_STORED_KEY: made-up-stored\n")]);
    let map = fixture.map();

    assert_eq!(
        unread_files(&map),
        vec![(
            "additional".to_string(),
            added[0].clone(),
            "is named like a secrets file; not opened".to_string(),
        )],
        "a file of that name is refused wherever it is"
    );
    assert_never_shown(&map, &["made-up-stored"]);
}

#[test]
fn a_link_to_gooses_secrets_file_under_another_name_is_refused() {
    let mut fixture = Fixture::new();
    let secrets = fixture.user_file().with_file_name("secrets.yaml");
    write(&secrets, "FX_STORED_KEY: made-up-stored\n");
    let link = fixture.scratch.root().join("innocent.yaml");
    std::os::unix::fs::symlink(&secrets, &link).expect("a link");
    fixture.set("GOOSE_ADDITIONAL_CONFIG_FILES", &text(&link));
    let map = fixture.map();

    assert_eq!(
        unread_files(&map),
        vec![(
            "additional".to_string(),
            link,
            "is goose's secrets file; not opened".to_string(),
        )],
        "the link reaches goose's secrets file"
    );
    assert!(rows(&map, "FX_STORED_KEY").is_empty(), "nothing is mapped");
    assert_never_shown(&map, &["made-up-stored"]);
}

#[test]
fn an_empty_table_in_a_higher_layer_shadows_nothing_and_is_not_shadowed() {
    let fixture = Fixture::new();
    fixture.system(
        "extensions:\n  fx-one:\n    enabled: true\nproviders:\n  fx-a:\n    model: model-a\n",
    );
    fixture.user("extensions:\n  fx-one: {}\nproviders: {}\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "extensions.fx-one"),
        vec![("user", ValueNotRead, None)],
        "an empty entry is merged, not shadowed"
    );
    assert_eq!(
        rows(&map, "providers"),
        vec![("user", ValueNotRead, None)],
        "an empty table is merged, not shadowed"
    );
    assert_eq!(
        rows(&map, "extensions.fx-one.enabled"),
        vec![("system", InEffect, Some(json!(true)))],
        "the lower field is kept"
    );
}

#[test]
fn credential_and_listed_keys_are_not_walked_into() {
    let fixture = Fixture::new();
    fixture.user(
        "oauthAccount:\n  made-up-account: 1\nfx_sensitive:\n  made-up-inner: 2\nextensions:\n  fx-one:\n    oauthAccount:\n      made-up-nested: 3\n",
    );
    let map = fixture.map();

    for key in [
        "oauthAccount",
        "fx_sensitive",
        "extensions.fx-one.oauthAccount",
    ] {
        assert_eq!(
            rows(&map, key),
            vec![("user", ValueNotRead, None)],
            "{key} is one row, with no name from inside it"
        );
    }
    assert_never_shown(
        &map,
        &["made-up-account", "made-up-inner", "made-up-nested"],
    );
}

#[test]
fn a_link_to_a_secrets_file_elsewhere_is_refused() {
    let mut fixture = Fixture::new();
    let secrets = fixture.scratch.root().join("elsewhere/secrets.yaml");
    write(&secrets, "FX_STORED_KEY: made-up-stored\n");
    let link = fixture.scratch.root().join("innocent.yaml");
    std::os::unix::fs::symlink(&secrets, &link).expect("a link");
    fixture.set("GOOSE_ADDITIONAL_CONFIG_FILES", &text(&link));
    let map = fixture.map();

    assert_eq!(
        unread_files(&map),
        vec![(
            "additional".to_string(),
            link,
            "is named like a secrets file; not opened".to_string(),
        )],
        "the name the link leads to counts"
    );
    assert_never_shown(&map, &["made-up-stored", "FX_STORED_KEY"]);
}

#[test]
fn an_ordinary_link_is_followed() {
    let fixture = Fixture::new();
    let real = fixture.scratch.root().join("dotfiles/goose.yaml");
    write(&real, "GOOSE_MAX_TURNS: 5\n");
    fs::create_dir_all(fixture.user_file().parent().expect("a parent")).expect("the folder");
    std::os::unix::fs::symlink(&real, fixture.user_file()).expect("a link");

    assert_eq!(
        rows(&fixture.map(), "GOOSE_MAX_TURNS"),
        vec![("user", InEffect, Some(json!(5)))],
        "goose follows the link, so the reader does"
    );
}

#[test]
fn an_unread_file_puts_the_provider_in_doubt() {
    const PROVIDERS: &str =
        "providers:\n  fx-a:\n    model: model-a\n  fx-b:\n    model: model-b\n";
    for (system, user) in [
        (format!("active_provider: fx-a\n{PROVIDERS}"), String::new()),
        (String::new(), PROVIDERS.to_string()),
    ] {
        let mut fixture = Fixture::new();
        fixture.system(&system);
        fixture.additional(&[("alias.yaml", "fx_one: &a 1\nfx_two: *a\n")]);
        fixture.user(&user);
        fixture.set("GOOSE_MODEL", "made-up-model");
        let map = fixture.map();

        assert_eq!(
            rows(&map, "GOOSE_MODEL"),
            vec![("environment", InEffect, None)],
            "no row goes under a provider that is in doubt"
        );
        for key in ["providers.fx-a.model", "providers.fx-b.model"] {
            let found: Vec<_> = rows(&map, key)
                .iter()
                .map(|row| (row.1, row.2.is_some()))
                .collect();
            assert_eq!(
                found,
                vec![(ReadingStatus::NotDecided, true)],
                "{key} may or may not be replaced by GOOSE_MODEL"
            );
        }
    }
}

#[test]
fn old_provider_and_model_keys_are_shadowed_by_the_newer_ones() {
    let fixture = Fixture::new();
    fixture.user(
        "GOOSE_PROVIDER: fx-old\nGOOSE_MODEL: model-old\nactive_provider: fx-a\nproviders:\n  fx-a:\n    model: model-a\n",
    );
    let map = fixture.map();

    let unlisted = "value not read: usher's knowledge does not list this key";
    for (key, by) in [
        ("GOOSE_PROVIDER", "active_provider decides instead"),
        (
            "GOOSE_MODEL",
            "the active provider's own model decides instead",
        ),
    ] {
        assert_eq!(
            rows(&map, key),
            vec![("user", Shadowed, None)],
            "goose does not use the old {key} key here"
        );
        assert_eq!(
            notes(&map, key, "user"),
            vec![Some(format!("{unlisted}; {by}").as_str())],
            "the row says what decides"
        );
    }

    fixture.user("GOOSE_MODEL: model-old\nactive_provider: fx-a\n");
    assert_eq!(
        rows(&fixture.map(), "GOOSE_MODEL"),
        vec![("user", ValueNotRead, None)],
        "with no model of its own the provider takes the old key"
    );
}

#[test]
fn a_value_goose_may_read_differently_is_not_shown() {
    let why = "value not read: goose may read it differently";
    for written in ["0123", "!!str true", "99999999999999999999", "0x1A", "1e5"] {
        let fixture = Fixture::new();
        fixture.user(&format!("GOOSE_MAX_TURNS: {written}\n"));
        let map = fixture.map();
        assert_eq!(
            rows(&map, "GOOSE_MAX_TURNS"),
            vec![("user", ValueNotRead, None)],
            "{written} is shown as something else or not at all"
        );
        assert_eq!(notes(&map, "GOOSE_MAX_TURNS", "user"), vec![Some(why)]);
    }

    let fixture = Fixture::new();
    fixture.user("GOOSE_MAX_TURNS: \"0123\"\n");
    assert_eq!(
        rows(&fixture.map(), "GOOSE_MAX_TURNS"),
        vec![("user", InEffect, Some(json!("0123")))],
        "quoted text is the text"
    );
}

#[test]
fn a_built_in_extension_field_is_not_decided() {
    let fixture = Fixture::new();
    fixture.user("extensions:\n  developer:\n    enabled: false\n    type: stdio\n");
    let map = fixture.map();

    assert_eq!(
        rows(&map, "extensions.developer.type"),
        vec![("user", ReadingStatus::NotDecided, Some(json!("stdio")))],
        "goose rewrites its built-in entries on load"
    );
    assert_eq!(
        notes(&map, "extensions.developer.type", "user"),
        vec![Some(
            "goose rewrites its built-in extension entries on load"
        )]
    );
    assert_eq!(
        rows(&map, "extensions.developer.enabled"),
        vec![("user", InEffect, Some(json!(false)))],
        "goose keeps the switch"
    );
}

#[test]
fn a_relative_part_of_the_file_list_is_named_by_position() {
    let mut fixture = Fixture::new();
    fixture.system("GOOSE_MAX_TURNS: 1\n");
    let missing = text(&fixture.scratch.root().join("absent.yaml"));
    fixture.set(
        "GOOSE_ADDITIONAL_CONFIG_FILES",
        &format!("{missing}:made-up-folder/added.yaml"),
    );
    let map = fixture.map();

    assert_eq!(
        unread_files(&map),
        vec![(
            "additional".to_string(),
            PathBuf::from("entry 2"),
            "is a relative path, so usher cannot place it".to_string(),
        )],
        "a relative part is not echoed"
    );
    assert_eq!(
        notes(&map, "GOOSE_MAX_TURNS", "system"),
        vec![Some("entry 2 was not read and may override this")]
    );
    assert_never_shown(&map, &["made-up-folder"]);
}

const UNSETTLED: &str = "which provider and model goose uses is not settled";
const TWO_MODELS: &str = "providers:\n  fx-a:\n    model: model-a\n  fx-b:\n    model: model-b\n";

/// GOOSE_MODEL is set and the files do not settle the provider: its row stays at its name.
fn assert_model_sits_at_its_own_name(fixture: &mut Fixture, why: &str) {
    fixture.set("GOOSE_MODEL", "made-up-model");
    let map = fixture.map();
    assert_eq!(
        rows(&map, "GOOSE_MODEL")[0],
        ("environment", InEffect, None),
        "{why}"
    );
    assert_eq!(
        notes(&map, "providers.fx-a.model", "user"),
        vec![Some(UNSETTLED)],
        "{why}"
    );
}

#[test]
fn an_unread_file_below_the_deciding_key_leaves_the_provider_unsettled() {
    let mut fixture = Fixture::new();
    fixture.system("fx_one: &a 1\nfx_two: *a\n");
    fixture.user(&format!("active_provider: fx-a\n{TWO_MODELS}"));
    assert_model_sits_at_its_own_name(&mut fixture, "a file goose loads was not read");
}

#[test]
fn a_shadowed_model_row_stays_shadowed_when_nothing_is_settled() {
    let mut fixture = Fixture::new();
    fixture.system("providers:\n  fx-a:\n    model: model-low\n");
    fixture.user(&format!("active_provider: fx-a\n{TWO_MODELS}"));
    fixture.set("GOOSE_PROVIDER", "fx-b");
    let statuses: Vec<_> = rows(&fixture.map(), "providers.fx-a.model")
        .iter()
        .map(|row| (row.0, row.1))
        .collect();
    assert_eq!(
        statuses,
        vec![("user", ReadingStatus::NotDecided), ("system", Shadowed)],
        "the files alone shadow the lower row"
    );
}

#[test]
fn a_provider_from_an_unlisted_key_is_not_named_in_a_row_key() {
    let mut fixture = Fixture::new();
    fixture.user(&format!("GOOSE_PROVIDER: fx-a\n{TWO_MODELS}"));
    assert_model_sits_at_its_own_name(&mut fixture, "usher may not show that key's value");
}

#[test]
fn a_tagged_active_provider_is_not_treated_as_absent() {
    let mut fixture = Fixture::new();
    fixture.user(&format!(
        "active_provider: !x fx-a\nGOOSE_PROVIDER: fx-b\n{TWO_MODELS}"
    ));
    assert_model_sits_at_its_own_name(&mut fixture, "the deciding key is not a plain string");
}

#[test]
fn a_model_a_higher_file_removed_no_longer_counts() {
    for providers in ["providers:\n", "providers:\n  fx-a: 5\n"] {
        let fixture = Fixture::new();
        fixture.system("providers:\n  fx-a:\n    model: model-a\n");
        fixture.user(&format!(
            "GOOSE_MODEL: model-old\nactive_provider: fx-a\n{providers}"
        ));
        assert_eq!(
            rows(&fixture.map(), "GOOSE_MODEL"),
            vec![("user", ValueNotRead, None)],
            "{providers:?} leaves the old key deciding"
        );
    }
}

#[test]
fn a_built_in_switch_is_decided_only_by_its_own_value() {
    let fixture = Fixture::new();
    fixture.system("extensions:\n  developer:\n    enabled: true\n");
    fixture.user("extensions:\n  developer:\n    enabled: 'yes'\n");
    assert_eq!(
        rows(&fixture.map(), "extensions.developer.enabled")[0].1,
        ReadingStatus::NotDecided,
        "another file's boolean does not decide this row"
    );
}

#[test]
fn a_tag_on_a_key_a_list_or_a_table_leaves_the_file_unread() {
    for yaml in [
        "!x GOOSE_MODE: auto\n",
        "GOOSE_MODE: !x [auto]\n",
        "extensions: !x\n  fx-one:\n    enabled: true\n",
    ] {
        let fixture = Fixture::new();
        fixture.user(yaml);
        let reasons: Vec<_> = unread_files(&fixture.map())
            .into_iter()
            .map(|unread| unread.2)
            .collect();
        assert_eq!(
            reasons,
            vec!["has a YAML tag on a key, list or table, which usher does not read"],
            "{yaml:?}"
        );
    }
}

#[test]
fn a_pipe_is_refused_before_it_is_opened() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.user_file().parent().expect("a parent")).expect("the folder");
    // With no permissions an open would fail first, so the reason shows none was tried.
    nix::unistd::mkfifo(&fixture.user_file(), nix::sys::stat::Mode::empty()).expect("a pipe");
    let reasons: Vec<_> = unread_files(&fixture.map())
        .into_iter()
        .map(|unread| unread.2)
        .collect();
    assert_eq!(reasons, vec!["is not a regular file"]);
}

const DOUBTFUL: &str = "usher cannot tell whether goose loads this provider entry";

/// The status of the user file's row for `key`, where it has one.
fn user_status(map: &SettingsMap, key: &str) -> Option<ReadingStatus> {
    rows(map, key)
        .iter()
        .find(|row| row.0 == "user")
        .map(|row| row.1)
}

#[test]
fn an_entry_decides_only_when_usher_can_tell_goose_loads_it() {
    use ReadingStatus::{NotDecided, OverriddenByEnvironment};
    // the entry's lines; the old key's status; the model row's status
    let sound = "{enabled: true, configured: false, model: model-a}";
    let shapes = [
        (sound, Shadowed, InEffect),
        ("{model: \"\"}", ValueNotRead, InEffect),
        ("{model: }", NotDecided, NotDecided),
        ("{model: 5}", NotDecided, NotDecided),
        ("{model: !x model-a}", NotDecided, NotDecided),
        ("{enabled: \"yes\", model: model-a}", NotDecided, NotDecided),
        ("{configured: 1, model: model-a}", NotDecided, NotDecided),
    ];
    let mut files: Vec<_> = shapes
        .iter()
        .map(|(entry, old, model)| (format!("providers:\n  fx-a: {entry}\n"), *old, Some(*model)))
        .collect();
    files.push((
        "providers: \"fx-a: {model: model-a}\"\n".to_string(),
        NotDecided,
        None,
    ));

    for (providers, old, model) in files {
        let mut fixture = Fixture::new();
        fixture.user(&format!(
            "GOOSE_MODEL: model-old\nactive_provider: fx-a\n{providers}"
        ));
        let map = fixture.map();
        assert_eq!(user_status(&map, "GOOSE_MODEL"), Some(old), "{providers:?}");
        assert_eq!(
            user_status(&map, "providers.fx-a.model"),
            model,
            "{providers:?}"
        );
        if old == NotDecided {
            let note = notes(&map, "GOOSE_MODEL", "user")[0].unwrap_or_default();
            assert!(note.ends_with(DOUBTFUL), "{providers:?}: {note}");
        }

        // Another provider is active: the old key is not this entry's to decide.
        fixture.user(&format!(
            "GOOSE_MODEL: model-old\nactive_provider: fx-b\n{providers}"
        ));
        let map = fixture.map();
        if !providers.starts_with("providers: \"") {
            assert_eq!(
                user_status(&map, "GOOSE_MODEL"),
                Some(ValueNotRead),
                "{providers:?}"
            );
            assert_eq!(
                user_status(&map, "providers.fx-a.model"),
                model,
                "{providers:?}"
            );
        }

        fixture.user(&format!(
            "GOOSE_MODEL: model-old\nactive_provider: fx-a\n{providers}"
        ));
        fixture.set("PROVIDERS", "made-up-table");
        let map = fixture.map();
        assert_eq!(
            user_status(&map, "GOOSE_MODEL"),
            Some(NotDecided),
            "{providers:?} under PROVIDERS"
        );
        let note = notes(&map, "GOOSE_MODEL", "user")[0].unwrap_or_default();
        assert!(note.ends_with(UNSETTLED), "{providers:?}: {note}");
        assert_eq!(
            user_status(&map, "providers.fx-a.model"),
            model.map(|_| OverriddenByEnvironment),
            "{providers:?} under PROVIDERS"
        );
    }
}

#[test]
fn the_merged_entry_is_what_is_judged() {
    let fixture = Fixture::new();
    fixture.system("providers:\n  fx-a:\n    model: model-a\n");
    fixture.user(
        "GOOSE_MODEL: model-old\nactive_provider: fx-a\nproviders:\n  fx-a:\n    enabled: \"yes\"\n",
    );
    let map = fixture.map();
    assert_eq!(
        user_status(&map, "GOOSE_MODEL"),
        Some(ReadingStatus::NotDecided)
    );
    assert_eq!(
        rows(&map, "providers.fx-a.model")
            .iter()
            .map(|row| (row.0, row.1))
            .collect::<Vec<_>>(),
        vec![("system", ReadingStatus::NotDecided)]
    );
}

#[test]
fn the_old_model_key_is_unsettled_by_an_unread_file_below_it() {
    let fixture = Fixture::new();
    fixture.system("fx_one: &a 1\nfx_two: *a\n");
    fixture.user("GOOSE_MODEL: model-old\nactive_provider: fx-a\n");
    let map = fixture.map();
    assert_eq!(
        user_status(&map, "GOOSE_MODEL"),
        Some(ReadingStatus::NotDecided)
    );
    let note = notes(&map, "GOOSE_MODEL", "user")[0].unwrap_or_default();
    assert!(note.ends_with(UNSETTLED), "{note}");
}
