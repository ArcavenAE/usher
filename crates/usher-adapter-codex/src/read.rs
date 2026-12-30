//! The reader of one `config/read` reply.
//!
//! Which layer applies: for a list or a table in the highest enabled layer that holds the
//! key, that layer; codex leaves origins of lower layers behind, so none of them counts
//! against it. For a single value, the layer codex names as the key's origin, unless a
//! higher layer holds a list or a table there. The answer must also agree with the value
//! in the reply's effective `config`. Where any of this fails the key is not decided:
//! a managed requirement, another spelling of the key or a reply usher does not
//! understand can all cause it.
//!
//! Values are kept only for keys knowledge marks readable (AD-8), and never for a list
//! that holds a table, whose keys knowledge cannot vouch for. Trust records (`projects`
//! and `hooks.state`) are not shown.

use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use nix::{errno::Errno, fcntl::OFlag};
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
/// The tables that hold trust records: directories codex trusts, and hooks it trusts.
const TRUST_TABLES: [&[&str]; 2] = [&["projects"], &["hooks", "state"]];
const DEPTH_LIMIT: usize = 8;
/// The largest project config file the cross-check opens.
const FILE_LIMIT: u64 = 1024 * 1024;
const UNKNOWN_LAYER: &str = "usher does not know this layer type";
const UNLISTED: &str = "key not marked readable";
const CREDENTIAL: &str = "credential key; not opened";
const TOO_DEEP: &str = "deeper keys not listed (depth limit 8)";
const TABLE: &str = "codex merges tables across layers; not decided";
const NOT_REPORTED: &str = "declared in this file; codex did not report the key for this layer";
const VERSION_UNPARSED: &str = "codex version not known, so no key is marked readable";
const VERSION_UNCOVERED: &str = "harness knowledge lists no codex settings keys for this version";
const HOLDS_TABLE: &str = "the list holds a table; value not kept";
const NO_ORIGIN: &str = "codex names no layer for this value; a managed requirement may set it";
const OTHER_ORIGIN: &str = "codex names a layer that does not hold this value; not decided";
const BELOW_AGGREGATE: &str = "codex names a layer below a higher list or table; not decided";
const NO_ELEMENT_ORIGIN: &str =
    "codex does not name this layer for every element of the list; not decided";
const MERGED_SWITCH: &str = "codex may keep the lower switch under the higher table; not decided";
/// The features whose lower boolean codex keeps when a higher layer holds a table.
const MERGED_SWITCHES: [&str; 4] = ["code_mode", "multi_agent_v2", "network_proxy", "sleep_tool"];
const LIMITED: &str = "a requirement limits or replaces this key; not decided";
const REQUIREMENTS_UNREAD: &str = "codex's requirements were not read; not decided";
const SERVER: &str = "codex may turn a server off elsewhere; not decided";
const DIFFERS: &str = "codex does not report this as the value in use; not decided";

/// One layer of the reply.
pub(crate) struct Layer<'a> {
    pub(crate) name: &'a Value,
    pub(crate) kind: &'a str,
    pub(crate) source: PathBuf,
    pub(crate) disabled: Option<&'a str>,
    pub(crate) config: Option<&'a Map<String, Value>>,
}

impl Layer<'_> {
    pub(crate) fn known(&self) -> bool {
        KNOWN_LAYERS.contains(&self.kind)
    }
}

/// What a walk found at one path.
#[derive(Clone, Copy)]
enum Found<'a> {
    Listed(&'a SettingsKeyFact, &'a Value),
    Named(&'static str),
}

/// Which layer applies for a key.
#[derive(Clone, Copy)]
enum Winner {
    Layer(usize),
    Undecided(&'static str),
}

/// Turns the `result` of a `config/read` reply, asked with `includeLayers`, into the
/// settings map of that directory.
///
/// Values appear only for keys knowledge marks readable and not sensitive (AD-8). The
/// harness version is left out of the map when it does not parse. Each
/// project layer's `config.toml` is read as the cross-check, so a key codex ignores there
/// is shown as declared and not read.
///
/// # Errors
///
/// A reply without layers, with a layer that has no name, or with a project layer that
/// names no absolute folder, is refused.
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
    let unlisted = match &version {
        None => VERSION_UNPARSED,
        Some(_) if listed.is_empty() => VERSION_UNCOVERED,
        Some(_) => UNLISTED,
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
            walk(
                config,
                &mut Vec::new(),
                &listed,
                unlisted,
                &mut |path, found| {
                    keys.entry(path).or_default().push((rank, found));
                },
            );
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
        walk(
            &declared,
            &mut Vec::new(),
            &listed,
            unlisted,
            &mut |path, _| {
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
                    note: Some(NOT_REPORTED.to_string()),
                };
                rows.push((path, rank, reading));
            },
        );
    }
    rows.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));

    Ok(SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: version.map(|_| harness_version.to_string()),
        readings: rows.into_iter().map(|row| row.2).collect(),
        skipped_layers,
        not_observed,
        trust: None,
        loaded_skills: Vec::new(),
    })
}

/// [`map_config_read`] with what codex's `configRequirements/read` answered; `None` when
/// that request failed. A key a requirement limits or replaces is not decided, because
/// `config/read` does not show a limit and can credit a required value to a user's file.
pub fn map_config_read_required(
    knowledge: &KnowledgeFile,
    harness_version: &str,
    result: &Value,
    requirements: Option<&Value>,
) -> Result<SettingsMap, UsherError> {
    let mut map = map_config_read(knowledge, harness_version, result)?;
    // Only an explicit answer counts: `null` there means no limits.
    let (limited, why) = match requirements.and_then(|reply| reply.get("requirements")) {
        Some(limits) => (limited_keys(Some(limits)), LIMITED),
        None => (
            [
                "approval_policy",
                "approvals_reviewer",
                "sandbox_mode",
                "web_search",
                "features",
                "model_provider",
                "model_providers",
            ]
            .map(str::to_string)
            .to_vec(),
            REQUIREMENTS_UNREAD,
        ),
    };
    for reading in &mut map.readings {
        let decided = matches!(
            reading.status,
            ReadingStatus::InEffect | ReadingStatus::Shadowed
        );
        let hit = limited.iter().any(|key| under(&reading.key, key));
        // codex can turn a server off for reasons `config/read` does not show.
        let server = under(&reading.key, "mcp_servers") && reading.key.ends_with(".enabled");
        if decided && (hit || server) {
            reading.status = ReadingStatus::NotDecided;
            reading.value = None;
            reading.note = Some(if hit { why } else { SERVER }.to_string());
        }
    }
    Ok(map)
}

/// Whether the printed key is `table` or sits under it.
pub(crate) fn under(key: &str, table: &str) -> bool {
    key.strip_prefix(table)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The printed keys a requirements reply limits or replaces.
fn limited_keys(requirements: Option<&Value>) -> Vec<String> {
    let has = |field: &str| {
        requirements
            .and_then(|r| r.get(field))
            .filter(|v| !v.is_null())
    };
    let mut keys = Vec::new();
    for (field, limits) in [
        ("allowedApprovalPolicies", &["approval_policy"][..]),
        (
            "allowedApprovalsReviewers",
            &["approvals_reviewer", "features.guardianv2"][..],
        ),
        ("allowedSandboxModes", &["sandbox_mode"][..]),
        ("allowedWebSearchModes", &["web_search"][..]),
        ("modelProvider", &["model_provider"][..]),
    ] {
        if has(field).is_some() {
            keys.extend(limits.iter().map(|key| key.to_string()));
        }
    }
    for (field, table) in [
        ("featureRequirements", "features"),
        ("modelProviders", "model_providers"),
    ] {
        if let Some(named) = has(field).and_then(Value::as_object) {
            keys.extend(
                named
                    .keys()
                    .map(|name| print_path(&[table.to_string(), name.clone()])),
            );
        }
    }
    keys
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
pub(crate) fn layers(result: &Value) -> Result<Vec<Layer<'_>>, UsherError> {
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
            if kind == "project" && !has_absolute_folder(name) {
                return Err(refused(
                    "a project layer names its folder",
                    "a project layer has no absolute `dotCodexFolder`",
                ));
            }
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

/// Whether a project layer names a folder usher can read without guessing where from.
fn has_absolute_folder(name: &Value) -> bool {
    name.get("dotCodexFolder")
        .and_then(Value::as_str)
        .is_some_and(|folder| Path::new(folder).is_absolute())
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
    unlisted: &'static str,
    report: &mut impl FnMut(Vec<String>, Found<'a>),
) {
    for (name, value) in table {
        path.push(name.clone());
        if TRUST_TABLES.iter().any(|trust| path == trust) {
            path.pop();
            continue;
        }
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
                        walk(child, path, listed, unlisted, report);
                    }
                }
                _ => report(path.clone(), Found::Named(unlisted)),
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

/// The layer that applies for a key. `None` when no enabled layer holds it, or when no
/// holder has a value usher reads.
fn winner(
    result: &Value,
    layers: &[Layer<'_>],
    path: &[String],
    holders: &[(usize, Found<'_>)],
) -> Option<Winner> {
    let enabled: Vec<(usize, &Value)> = holders
        .iter()
        .filter_map(|&(rank, found)| match found {
            Found::Listed(_, value) if layers[rank].disabled.is_none() => Some((rank, value)),
            _ => None,
        })
        .collect();
    let &(highest, value) = enabled.first()?;
    // A table's own row says it is not decided, and it replaces what is below it.
    if value.is_object() {
        if path.len() == 2
            && path[0] == "features"
            && MERGED_SWITCHES.contains(&path[1].as_str())
            && enabled.iter().any(|(_, lower)| lower.is_boolean())
        {
            return Some(Winner::Undecided(MERGED_SWITCH));
        }
        return Some(Winner::Layer(highest));
    }
    let (rank, value) = if value.is_array() {
        (highest, value)
    } else {
        let Some(origin) = result
            .get("origins")
            .and_then(|origins| origins.get(path.join(".")))
            .and_then(|origin| origin.get("name"))
        else {
            return Some(Winner::Undecided(NO_ORIGIN));
        };
        let Some(at) = enabled
            .iter()
            .position(|&(rank, _)| layers[rank].name == origin)
        else {
            return Some(Winner::Undecided(OTHER_ORIGIN));
        };
        if enabled[..at]
            .iter()
            .any(|(_, higher)| higher.is_array() || higher.is_object())
        {
            return Some(Winner::Undecided(BELOW_AGGREGATE));
        }
        enabled[at]
    };
    if let Some(items) = value.as_array()
        && !items.iter().enumerate().all(|(index, item)| {
            item.is_object()
                || item.is_array()
                || origin_of(result, &format!("{}.{index}", path.join(".")))
                    == Some(layers[rank].name)
        })
    {
        return Some(Winner::Undecided(NO_ELEMENT_ORIGIN));
    }
    if effective(result, path) == Some(value) {
        Some(Winner::Layer(rank))
    } else {
        Some(Winner::Undecided(DIFFERS))
    }
}

/// The layer name codex gives as the origin of one printed key.
fn origin_of<'a>(result: &'a Value, key: &str) -> Option<&'a Value> {
    result.get("origins")?.get(key)?.get("name")
}

/// The value codex says it uses at `path`.
fn effective<'a>(result: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter()
        .try_fold(result.get("config")?, |value, segment| value.get(segment))
}

/// Whether a value is a list with a table anywhere inside it.
fn holds_table(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item.is_object() || holds_table(item))
    })
}

fn reading(
    path: &[String],
    layer: &Layer<'_>,
    rank: usize,
    winner: Option<Winner>,
    found: Found<'_>,
) -> SettingReading {
    let listed = match found {
        Found::Listed(fact, value) => Some((fact, value)),
        Found::Named(_) => None,
    };
    let table = listed.is_some_and(|(_, value)| value.is_object());
    let (status, mut note) = if layer.disabled.is_some() {
        (ReadingStatus::Unread, None)
    } else if !layer.known() {
        (ReadingStatus::NotChecked, Some(UNKNOWN_LAYER))
    } else if let Found::Named(note) = found {
        (ReadingStatus::ValueNotRead, Some(note))
    } else if table {
        (ReadingStatus::NotDecided, Some(TABLE))
    } else {
        match winner {
            Some(Winner::Undecided(why)) => (ReadingStatus::NotDecided, Some(why)),
            Some(Winner::Layer(winner)) if winner == rank => (ReadingStatus::InEffect, None),
            Some(Winner::Layer(winner)) if rank < winner => (ReadingStatus::Unread, None),
            _ => (ReadingStatus::Shadowed, None),
        }
    };
    let shown = matches!(status, ReadingStatus::InEffect | ReadingStatus::Shadowed);
    let mut value = listed
        .filter(|(fact, _)| shown && !fact.sensitive())
        .map(|(_, value)| value);
    if value.is_some_and(holds_table) {
        value = None;
        note = Some(HOLDS_TABLE);
    }
    SettingReading {
        key: print_path(path),
        layer: layer.kind.to_string(),
        source_path: layer.source.clone(),
        method: ReadingMethod::HarnessReported,
        status,
        entry_index: None,
        value: value.cloned(),
        note: note.map(str::to_string),
    }
}

/// The names a project config file declares, with every value dropped. `None` when there
/// is no file. The reason for a failure never quotes the file.
fn declared(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let Some(text) = project_text(path)? else {
        return Ok(None);
    };
    let document: DocumentMut = text.parse().map_err(|_| "is not valid TOML".to_string())?;
    Ok(Some(names(document.as_table(), 0)))
}

/// The text of a project config file. A repository controls what is here, so the file is
/// opened once without following a link and without waiting on a pipe, the opened file is
/// the one checked, and no more than the limit plus one byte is read. A link in a parent
/// directory is still followed.
fn project_text(path: &Path) -> Result<Option<String>, String> {
    let not_regular = || "is not a regular file".to_string();
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(path)
    {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) if why.raw_os_error() == Some(Errno::ELOOP as i32) => return Err(not_regular()),
        Err(why) => return Err(format!("cannot be opened: {}", why.kind())),
    };
    let found = file
        .metadata()
        .map_err(|why| format!("cannot be read: {}", why.kind()))?;
    if !found.is_file() {
        return Err(not_regular());
    }
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|why| format!("cannot be read: {}", why.kind()))?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err("is larger than 1 MiB".to_string());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "is not UTF-8 text".to_string())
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
pub(crate) fn print_path(segments: &[String]) -> String {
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
