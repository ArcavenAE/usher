//! The reader of one `config/read` reply.
//!
//! Which layer applies: the layer codex names as the key's origin, and without an origin
//! for the key itself, the highest enabled layer that holds it. A list has origins per
//! element only, which codex leaves behind from lower layers, so a list follows the second
//! rule. Values are kept only for keys knowledge marks readable (AD-8). Trust records
//! (`projects`) are not shown.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};
use toml_edit::{DocumentMut, TableLike};
use usher_core::{
    NotObserved, ReadingMethod, ReadingStatus, SettingReading, SettingsMap, SkippedLayer,
    UsherError,
};
use usher_knowledge::{KnowledgeFile, SettingsKeyFact, Version};

use crate::HARNESS;

/// The layer types codex 0.160.1 declares.
const KNOWN_LAYERS: [&str; 9] = [
    "enterpriseManaged",
    "legacyManagedConfigTomlFromFile",
    "legacyManagedConfigTomlFromMdm",
    "mdm",
    "packagedDefaults",
    "project",
    "sessionFlags",
    "system",
    "user",
];
/// The table that holds trust records.
const TRUST_TABLE: &str = "projects";
const DEPTH_LIMIT: usize = 8;
/// The largest project config file the cross-check opens.
const FILE_LIMIT: u64 = 1024 * 1024;
const UNKNOWN_LAYER: &str = "usher does not know this layer type";
const UNLISTED: &str = "key not marked readable";
const CREDENTIAL: &str = "credential key; not opened";
const TOO_DEEP: &str = "deeper keys not listed (depth limit 8)";
const TABLE: &str = "codex merges tables across layers; not decided";
const IGNORED: &str = "declared in this file and ignored: codex does not report it for this layer";

/// One layer of the reply.
struct Layer<'a> {
    name: &'a Value,
    kind: &'a str,
    source: PathBuf,
    disabled: Option<&'a str>,
    config: Option<&'a Map<String, Value>>,
}

impl Layer<'_> {
    fn known(&self) -> bool {
        KNOWN_LAYERS.contains(&self.kind)
    }
}

/// What a walk found at one path.
#[derive(Clone, Copy)]
enum Found<'a> {
    Listed(&'a SettingsKeyFact, &'a Value),
    Named(&'static str),
}

/// Turns the `result` of a `config/read` reply, asked with `includeLayers`, into the
/// settings map of that directory.
///
/// Values appear only for keys knowledge marks readable and not sensitive (AD-8). Each
/// project layer's `config.toml` is read as the cross-check, so a key codex ignores there
/// is shown as declared and not read.
///
/// # Errors
///
/// A reply without layers, or with a layer that has no name, is refused.
pub fn map_config_read(
    knowledge: &KnowledgeFile,
    harness_version: &str,
    result: &Value,
) -> Result<SettingsMap, UsherError> {
    let layers = layers(result)?;
    let version = Version::parse(harness_version).ok();
    let listed: Vec<&SettingsKeyFact> = match &version {
        Some(version) => knowledge
            .items_for(HARNESS, version)
            .filter_map(|item| item.settings_key())
            .collect(),
        None => Vec::new(),
    };

    let mut skipped_layers = Vec::new();
    // Every path any layer sets, with what each of those layers holds there.
    let mut keys: BTreeMap<Vec<String>, Vec<(usize, Found<'_>)>> = BTreeMap::new();
    for (rank, layer) in layers.iter().enumerate() {
        let reason = match layer.disabled {
            Some(reason) => Some(reason),
            None => (!layer.known()).then_some(UNKNOWN_LAYER),
        };
        if let Some(reason) = reason {
            skipped_layers.push(SkippedLayer {
                layer: layer.kind.to_string(),
                reason: reason.to_string(),
            });
        }
        if let Some(config) = layer.config {
            walk(config, &mut Vec::new(), &listed, &mut |path, found| {
                keys.entry(path).or_default().push((rank, found));
            });
        }
    }

    let mut rows: Vec<(Vec<String>, usize, SettingReading)> = Vec::new();
    for (path, holders) in &keys {
        let winner = winner(result, &layers, path, holders);
        for &(rank, found) in holders {
            let layer = &layers[rank];
            let reading = reading(path, layer, rank, winner, found);
            rows.push((path.clone(), rank, reading));
        }
    }

    let mut not_observed = vec![NotObserved::CommandLine];
    for (rank, layer) in layers.iter().enumerate() {
        if layer.kind != "project" {
            continue;
        }
        let declared = match declared(&layer.source) {
            Ok(Some(declared)) => declared,
            Ok(None) => continue,
            Err(reason) => {
                not_observed.push(NotObserved::FileNotRead {
                    layer: layer.kind.to_string(),
                    path: layer.source.clone(),
                    reason,
                });
                continue;
            }
        };
        walk(&declared, &mut Vec::new(), &listed, &mut |path, _| {
            if layer.config.is_some_and(|config| holds(config, &path)) {
                return;
            }
            let reading = SettingReading {
                key: print_path(&path),
                layer: layer.kind.to_string(),
                source_path: layer.source.clone(),
                method: ReadingMethod::Rebuilt,
                status: ReadingStatus::Unread,
                entry_index: None,
                value: None,
                note: Some(IGNORED.to_string()),
            };
            rows.push((path, rank, reading));
        });
    }
    rows.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));

    Ok(SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: Some(harness_version.to_string()),
        readings: rows.into_iter().map(|row| row.2).collect(),
        skipped_layers,
        not_observed,
    })
}

fn refused(check: &str, status: &str) -> UsherError {
    UsherError::new(
        "read codex's config/read reply",
        check,
        status,
        "check the codex version with `codex --version`, then report the reply's shape to usher",
    )
}

/// The reply's layers, highest first as codex sends them.
fn layers(result: &Value) -> Result<Vec<Layer<'_>>, UsherError> {
    let Some(layers) = result.get("layers").and_then(Value::as_array) else {
        return Err(refused(
            "the reply lists its layers",
            "the reply has no `layers` list",
        ));
    };
    layers
        .iter()
        .map(|layer| {
            let name = layer.get("name").unwrap_or(&Value::Null);
            let Some(kind) = name.get("type").and_then(Value::as_str) else {
                return Err(refused("every layer is named", "a layer has no name"));
            };
            Ok(Layer {
                name,
                kind,
                source: source(kind, name),
                disabled: layer.get("disabledReason").and_then(Value::as_str),
                config: layer.get("config").and_then(Value::as_object),
            })
        })
        .collect()
}

/// Where a layer comes from. Empty when the layer names no place.
fn source(kind: &str, name: &Value) -> PathBuf {
    let text = |field: &str| name.get(field).and_then(Value::as_str).unwrap_or_default();
    match kind {
        "project" => Path::new(text("dotCodexFolder")).join("config.toml"),
        "mdm" => PathBuf::from(format!("{}:{}", text("domain"), text("key"))),
        "enterpriseManaged" => PathBuf::from(text("id")),
        _ => PathBuf::from(text("file")),
    }
}

/// Walks one layer's table. A listed key is reported whole, the parents of listed keys are
/// descended, and everything else is reported by leaf name only.
fn walk<'a>(
    table: &'a Map<String, Value>,
    path: &mut Vec<String>,
    listed: &[&'a SettingsKeyFact],
    report: &mut impl FnMut(Vec<String>, Found<'a>),
) {
    for (name, value) in table {
        if path.is_empty() && name == TRUST_TABLE {
            continue;
        }
        path.push(name.clone());
        let fact = listed.iter().find(|fact| matches_key(fact.key(), path));
        if KnowledgeFile::is_credential_key(name) {
            report(path.clone(), Found::Named(CREDENTIAL));
        } else if let Some(fact) = fact {
            report(path.clone(), Found::Listed(fact, value));
        } else {
            match value {
                Value::Object(child) if !child.is_empty() => {
                    if path.len() >= DEPTH_LIMIT {
                        report(path.clone(), Found::Named(TOO_DEEP));
                    } else {
                        walk(child, path, listed, report);
                    }
                }
                _ => report(path.clone(), Found::Named(UNLISTED)),
            }
        }
        path.pop();
    }
}

/// Whether `path` is the listed key; `*` stands for one whole level.
fn matches_key(key: &str, path: &[String]) -> bool {
    key.split('.').count() == path.len()
        && key.split('.').zip(path).all(|(k, p)| k == "*" || k == p)
}

/// The rank of the layer that applies for a key, if any enabled layer holds it.
fn winner(
    result: &Value,
    layers: &[Layer<'_>],
    path: &[String],
    holders: &[(usize, Found<'_>)],
) -> Option<usize> {
    let origin = result
        .get("origins")
        .and_then(|origins| origins.get(path.join(".")))
        .and_then(|origin| origin.get("name"));
    let mut enabled = holders
        .iter()
        .map(|holder| holder.0)
        .filter(|&rank| layers[rank].disabled.is_none());
    enabled
        .clone()
        .find(|&rank| origin == Some(layers[rank].name))
        .or_else(|| enabled.next())
}

fn reading(
    path: &[String],
    layer: &Layer<'_>,
    rank: usize,
    winner: Option<usize>,
    found: Found<'_>,
) -> SettingReading {
    let listed = match found {
        Found::Listed(fact, value) => Some((fact, value)),
        Found::Named(_) => None,
    };
    let table = listed.is_some_and(|(_, value)| value.is_object());
    let (status, note) = if layer.disabled.is_some() {
        (ReadingStatus::Unread, None)
    } else if !layer.known() {
        (ReadingStatus::NotChecked, Some(UNKNOWN_LAYER))
    } else if let Found::Named(note) = found {
        (ReadingStatus::ValueNotRead, Some(note))
    } else if table {
        (ReadingStatus::NotDecided, Some(TABLE))
    } else if winner == Some(rank) {
        (ReadingStatus::InEffect, None)
    } else if winner.is_some_and(|winner| rank < winner) {
        (ReadingStatus::Unread, None)
    } else {
        (ReadingStatus::Shadowed, None)
    };
    let shown = matches!(status, ReadingStatus::InEffect | ReadingStatus::Shadowed);
    SettingReading {
        key: print_path(path),
        layer: layer.kind.to_string(),
        source_path: layer.source.clone(),
        method: ReadingMethod::HarnessReported,
        status,
        entry_index: None,
        value: listed
            .filter(|(fact, _)| shown && !fact.sensitive())
            .map(|(_, value)| value.clone()),
        note: note.map(str::to_string),
    }
}

/// The names a project config file declares, with every value dropped. `None` when there
/// is no file. The reason for a failure never quotes the file.
fn declared(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let found = match fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(format!("cannot be opened: {}", why.kind())),
    };
    // A repository can plant a link or a pipe here.
    if !found.is_file() {
        return Err("is not a regular file".to_string());
    }
    if found.len() > FILE_LIMIT {
        return Err("is larger than 1 MiB".to_string());
    }
    let text = fs::read_to_string(path).map_err(|why| format!("cannot be read: {}", why.kind()))?;
    let document: DocumentMut = text.parse().map_err(|_| "is not valid TOML".to_string())?;
    Ok(Some(names(document.as_table(), 0)))
}

fn names(table: &dyn TableLike, depth: usize) -> Map<String, Value> {
    table
        .iter()
        .map(|(name, item)| {
            let value = match item.as_table_like() {
                Some(child) if depth < DEPTH_LIMIT => Value::Object(names(child, depth + 1)),
                _ => Value::Null,
            };
            (name.to_string(), value)
        })
        .collect()
}

/// Whether an object holds the full key path, segment by segment.
fn holds(table: &Map<String, Value>, path: &[String]) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    match table.get(first) {
        Some(_) if rest.is_empty() => true,
        Some(Value::Object(inner)) => holds(inner, rest),
        _ => false,
    }
}

/// Segments joined with `.`; a segment with a dot, whitespace or a quote prints as a JSON
/// string so it stays one segment.
fn print_path(segments: &[String]) -> String {
    segments
        .iter()
        .map(|segment| {
            if segment.contains(['.', '"']) || segment.chars().any(char::is_whitespace) {
                Value::String(segment.clone()).to_string()
            } else {
                segment.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}
