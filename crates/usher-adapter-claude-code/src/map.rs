//! The settings map reader (Story 1.6, FR-14): which value is in effect for each setting
//! knowledge lists, from which layer, and why.
//!
//! A pure function over the source listing and the files it names. The order of layers,
//! the keys, their merge kinds, their scopes and their overrides all come from knowledge.
//! A key knowledge does not list is walked to its leaf paths and printed by name only, and
//! no value of a sensitive or unlisted key is kept. The harness is never run.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;
use std::io::Read;
use usher_core::{
    LaunchContext, NotObserved, ReadingMethod, ReadingStatus, SettingReading, SettingsMap,
    SkippedLayer, SourceListing, SourceStatus,
};
use usher_core::{TrustReading, TrustState};
use usher_knowledge::{
    Item, KnowledgeFile, MergeKind, Scopes, SettingsKeyFact, SourceLayer, Version,
};

use crate::{HARNESS, layer_name};

const NOT_GIVEN: &str = "reason: not given (usher does not call /status)";
const DEPTH_LIMIT: usize = 8;
const UNLISTED: &str = "key not marked readable";
const SENSITIVE_CHILD: &str = "key is sensitive";
const CLASSIFIER_PREFIX: &str = "autoMode.";

/// One listed key: the fact and the item that states it.
struct Listed<'a> {
    item: &'a Item,
    fact: &'a SettingsKeyFact,
    segments: Vec<&'a str>,
}

/// One source file read for the map.
struct Layer<'a> {
    name: &'a str,
    rank: usize,
    /// The position in the listed order once sorted by rank. Lower wins, also between two
    /// sources of one rank.
    place: usize,
    path: &'a Path,
    item_id: &'a str,
    /// How the source takes part: it decides values, it is skipped, or its version is not known.
    role: Role<'a>,
    /// The parsed top-level object, when the file could be read.
    object: Option<serde_json::Map<String, Value>>,
    /// Why the file could not be read, when it could not: never any of its bytes.
    unreadable: Option<String>,
    /// Set when this file holds a value not listed for a key: the harness then skips the
    /// file or only that entry, so nothing else it sets is decided.
    doubt: Option<String>,
}

/// Why the folder does not count as trusted.
struct TrustGap {
    reason: &'static str,
    /// A record says it is not trusted, as against usher not knowing.
    refused: bool,
}

enum Role<'a> {
    Decides,
    Skipped,
    Unknown(&'a str),
}

/// One occurrence of a listed key in one layer.
struct Occurrence<'a> {
    layer: &'a Layer<'a>,
    value: &'a Value,
}

/// A row with the key's segments, for sorting.
struct Row {
    segments: Vec<String>,
    rank: usize,
    reading: SettingReading,
}

pub(crate) fn map_settings(
    knowledge: &KnowledgeFile,
    listing: &SourceListing,
    context: &LaunchContext,
) -> SettingsMap {
    let installed = context
        .harness_version
        .as_deref()
        .and_then(|text| Version::parse(text).ok());
    let stack = layer_stack(knowledge, installed.as_ref());
    let listed: Vec<Listed<'_>> = match &installed {
        Some(version) => knowledge
            .items_for(HARNESS, version)
            .filter_map(|item| {
                item.settings_key().map(|fact| Listed {
                    item,
                    fact,
                    segments: fact.key().split('.').collect(),
                })
            })
            .collect(),
        None => Vec::new(),
    };

    let mut skipped_layers: Vec<SkippedLayer> = Vec::new();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut layers: Vec<Layer<'_>> = Vec::new();
    for source in &listing.sources {
        let Some(rank) = stack.iter().position(|name| *name == source.layer) else {
            missing.insert(source.layer.clone());
            continue;
        };
        let role = match &source.status {
            SourceStatus::InEffect => Role::Decides,
            SourceStatus::Unread { reason } => {
                skipped_layers.push(SkippedLayer {
                    layer: source.layer.clone(),
                    reason: format!("{reason}; {NOT_GIVEN}"),
                });
                Role::Skipped
            }
            SourceStatus::Shadowed { by } => {
                skipped_layers.push(SkippedLayer {
                    layer: source.layer.clone(),
                    reason: format!("shadowed by {}; {NOT_GIVEN}", by.display()),
                });
                Role::Skipped
            }
            SourceStatus::Unknown { reason } => Role::Unknown(reason),
            _ => Role::Unknown("status not recognized"),
        };
        let object = read_object(&source.path);
        layers.push(Layer {
            name: &source.layer,
            rank,
            place: 0,
            path: &source.path,
            item_id: &source.item_id,
            role,
            object: object.as_ref().ok().cloned(),
            unreadable: object.err(),
            doubt: None,
        });
    }
    layers.sort_by_key(|layer| layer.rank);
    for (place, layer) in layers.iter_mut().enumerate() {
        layer.place = place;
        layer.doubt = doubt(&listed, layer);
    }
    let trust = trust(knowledge, installed.as_ref(), context);
    let gap = trust_gap(context, trust.as_ref());

    let mut rows: Vec<Row> = Vec::new();
    let mut occurrences: Vec<Vec<Occurrence<'_>>> = listed.iter().map(|_| Vec::new()).collect();
    for layer in &layers {
        let Some(object) = &layer.object else {
            continue;
        };
        if let Role::Unknown(reason) = &layer.role {
            for name in object.keys() {
                rows.push(row(
                    vec![name.clone()],
                    layer,
                    ReadingStatus::Unknown,
                    None,
                    None,
                    Some((*reason).to_string()),
                ));
            }
            continue;
        }
        let mut path: Vec<String> = Vec::new();
        walk(
            object,
            &mut path,
            layer,
            &listed,
            &mut occurrences,
            &mut rows,
            UNLISTED,
        );
    }

    let unplaced: Vec<&Layer<'_>> = layers
        .iter()
        .filter(|l| match l.role {
            Role::Decides => l.object.is_none(),
            Role::Unknown(_) => true,
            Role::Skipped => false,
        })
        .collect();
    for (key, found) in listed.iter().zip(&occurrences) {
        decide(key, found, &unplaced, context, gap.as_ref(), &mut rows);
    }

    rows.sort_by(|a, b| {
        (&a.segments, a.rank, a.reading.entry_index).cmp(&(
            &b.segments,
            b.rank,
            b.reading.entry_index,
        ))
    });

    let mut not_observed = vec![
        NotObserved::CommandLine,
        NotObserved::EnvValues,
        NotObserved::ServerManagedValues,
    ];
    if listed.iter().any(|key| key.fact.key() == "model") {
        not_observed.push(NotObserved::OrganizationDefaultModel);
    }
    let classifier_set = rows.iter().any(|r| {
        r.reading.status == ReadingStatus::InEffect
            && listed.iter().any(|key| {
                key.fact.merge() == MergeKind::ListMerge
                    && key.fact.key().starts_with(CLASSIFIER_PREFIX)
                    && key.fact.key() == r.reading.key
            })
    });
    if classifier_set {
        not_observed.push(NotObserved::BuiltInClassifierRules);
    }
    for layer in &layers {
        if let Some(reason) = &layer.unreadable
            && !matches!(layer.role, Role::Skipped)
        {
            not_observed.push(NotObserved::FileNotRead {
                layer: layer.name.to_string(),
                path: layer.path.to_path_buf(),
                reason: reason.clone(),
            });
        }
    }
    not_observed.extend(missing.into_iter().map(NotObserved::LayerMissingFromStack));

    SettingsMap {
        harness: listing.harness.clone(),
        harness_version: listing.harness_version.clone(),
        readings: rows.into_iter().map(|r| r.reading).collect(),
        skipped_layers,
        not_observed,
        trust,
        loaded_skills: Vec::new(),
    }
}

/// The layer order from knowledge, highest first. Without a stack no layer is a settings
/// layer and the map has no rows.
fn layer_stack<'a>(knowledge: &'a KnowledgeFile, installed: Option<&Version>) -> Vec<&'a str> {
    knowledge
        .items()
        .iter()
        .filter(|item| item.harness() == HARNESS && !item.stack().is_empty())
        .find(|item| installed.is_none_or(|v| item.versions().contains(v)))
        .map(|item| item.stack().iter().map(String::as_str).collect())
        .unwrap_or_default()
}

/// The top-level object of a settings file, or why it could not be had. The reason names
/// the cause and, for bad JSON, the position; it never quotes the file.
fn read_object(path: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let bytes = fs::read(path).map_err(|why| format!("cannot be opened: {}", why.kind()))?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("is not a JSON object".to_string()),
        Err(why) => Err(format!(
            "is not valid JSON at line {} column {}",
            why.line(),
            why.column()
        )),
    }
}

fn row(
    segments: Vec<String>,
    layer: &Layer<'_>,
    status: ReadingStatus,
    entry_index: Option<u32>,
    value: Option<Value>,
    note: Option<String>,
) -> Row {
    Row {
        reading: SettingReading {
            key: print_path(&segments),
            layer: layer.name.to_string(),
            source_path: layer.path.to_path_buf(),
            method: ReadingMethod::Rebuilt,
            status,
            entry_index,
            value,
            note,
        },
        segments,
        rank: layer.rank,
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

/// Walks one object. A listed key is collected for deciding, the parents of listed keys are
/// descended, and everything else is walked to leaf paths and printed by name only.
fn walk<'a>(
    object: &'a serde_json::Map<String, Value>,
    path: &mut Vec<String>,
    layer: &'a Layer<'a>,
    listed: &[Listed<'_>],
    occurrences: &mut [Vec<Occurrence<'a>>],
    rows: &mut Vec<Row>,
    leaf_note: &str,
) {
    for (name, value) in object {
        path.push(name.clone());
        let found = listed.iter().position(|key| {
            key.segments
                .iter()
                .copied()
                .eq(path.iter().map(String::as_str))
        });
        if KnowledgeFile::is_credential_key(name) {
            rows.push(row(
                path.clone(),
                layer,
                ReadingStatus::ValueNotRead,
                None,
                None,
                Some("credential key; not opened".to_string()),
            ));
        } else if let Some(index) = found {
            occurrences[index].push(Occurrence { layer, value });
        } else if value.is_object()
            && listed.iter().any(|key| {
                key.segments.len() > path.len()
                    && key.segments.iter().zip(path.iter()).all(|(a, b)| *a == b)
            })
        {
            if let Value::Object(child) = value {
                walk(child, path, layer, listed, occurrences, rows, leaf_note);
            }
        } else {
            leaf(value, path, layer, rows, leaf_note);
        }
        path.pop();
    }
}

/// An unlisted value: an object is walked to its leaves, down to the depth limit.
fn leaf(value: &Value, path: &mut Vec<String>, layer: &Layer<'_>, rows: &mut Vec<Row>, note: &str) {
    match value {
        Value::Object(child) if !child.is_empty() => {
            if path.len() >= DEPTH_LIMIT {
                rows.push(row(
                    path.clone(),
                    layer,
                    ReadingStatus::ValueNotRead,
                    None,
                    None,
                    Some(format!(
                        "deeper keys not listed (depth limit {DEPTH_LIMIT})"
                    )),
                ));
                return;
            }
            for (name, inner) in child {
                path.push(name.clone());
                if KnowledgeFile::is_credential_key(name) {
                    rows.push(row(
                        path.clone(),
                        layer,
                        ReadingStatus::ValueNotRead,
                        None,
                        None,
                        Some("credential key; not opened".to_string()),
                    ));
                } else {
                    leaf(inner, path, layer, rows, note);
                }
                path.pop();
            }
        }
        _ => rows.push(row(
            path.clone(),
            layer,
            ReadingStatus::ValueNotRead,
            None,
            None,
            Some(note.to_string()),
        )),
    }
}

/// Whether an object holds the full key path, segment by segment.
fn holds_path(object: &serde_json::Map<String, Value>, segments: &[&str]) -> bool {
    let Some((first, rest)) = segments.split_first() else {
        return false;
    };
    match (object.get(*first), rest.is_empty()) {
        (Some(_), true) => true,
        (Some(Value::Object(inner)), false) => holds_path(inner, rest),
        _ => false,
    }
}

fn in_scope(fact: &SettingsKeyFact, layer: &str) -> bool {
    match fact.scopes() {
        Scopes::Layers(allowed) => allowed.iter().any(|l| layer_name(*l) == layer),
        _ => true,
    }
}

/// The value, when knowledge says this layer's file does not get it applied. It is matched
/// as written.
fn ignored_value<'a>(fact: &SettingsKeyFact, layer: &str, value: &'a Value) -> Option<&'a str> {
    let ignored = fact.ignored_values()?;
    let text = value.as_str()?;
    (ignored.layers().iter().any(|l| layer_name(*l) == layer)
        && ignored.values().iter().any(|v| v == text))
    .then_some(text)
}

/// Whether the value is one knowledge lists for the key; true when it lists none.
fn listed_value(fact: &SettingsKeyFact, value: &Value) -> bool {
    fact.valid_values().is_none_or(|valid| {
        value
            .as_str()
            .is_some_and(|text| valid.iter().any(|v| v == text))
    })
}

/// The value at the full key path, segment by segment.
fn value_at<'a>(
    object: &'a serde_json::Map<String, Value>,
    segments: &[&str],
) -> Option<&'a Value> {
    let (first, rest) = segments.split_first()?;
    let value = object.get(*first)?;
    if rest.is_empty() {
        Some(value)
    } else {
        value_at(value.as_object()?, rest)
    }
}

/// The note for a file that holds an unlisted value. A managed file keeps its other
/// entries, so it never gets one.
fn doubt(listed: &[Listed<'_>], layer: &Layer<'_>) -> Option<String> {
    if layer.name == "managed" || !matches!(layer.role, Role::Decides) {
        return None;
    }
    let object = layer.object.as_ref()?;
    let bad = listed.iter().find(|key| {
        value_at(object, &key.segments).is_some_and(|value| !listed_value(key.fact, value))
    })?;
    Some(format!(
        "the {} file holds a value not listed for {}; Claude Code skips the file or that entry",
        layer.name,
        bad.fact.key()
    ))
}

const WORKTREE: &str =
    "the repository is a git worktree, and usher does not look up the main checkout's trust";
const BAD_GIT: &str = "the .git file cannot be read or understood";
/// The largest `.git` file the worktree check reads.
const GIT_FILE_LIMIT: u64 = 4096;

/// Why a record for `root` would answer for the wrong folder: Claude Code keys the trust of
/// a worktree on the main checkout. A submodule's `.git` file names a folder with no
/// `commondir`, and it keeps its own record.
fn wrong_folder(root: &Path) -> Option<&'static str> {
    let dot_git = root.join(".git");
    match fs::metadata(&dot_git) {
        Ok(found) if found.is_file() => {}
        Ok(_) => return None,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(BAD_GIT),
    }
    let mut text = String::new();
    let read = fs::File::open(&dot_git)
        .and_then(|file| file.take(GIT_FILE_LIMIT).read_to_string(&mut text));
    let named = text
        .strip_prefix("gitdir:")
        .map(str::trim)
        .filter(|named| read.is_ok() && !named.is_empty())
        .map(|named| root.join(named))
        .filter(|named| named.is_dir());
    match named.map(|named| named.join("commondir").try_exists()) {
        Some(Ok(true)) => Some(WORKTREE),
        Some(Ok(false)) => None,
        _ => Some(BAD_GIT),
    }
}

/// Why this folder does not count as trusted; `None` when a record says it is. Trust given
/// in the home directory is not written down, so a record for it settles nothing.
fn trust_gap(context: &LaunchContext, trust: Option<&TrustReading>) -> Option<TrustGap> {
    let unknown = |reason| {
        Some(TrustGap {
            reason,
            refused: false,
        })
    };
    let Some(root) = &context.repo else {
        return unknown("usher does not look up trust outside a repository");
    };
    let same = |a: &Path, b: &Path| {
        a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
    };
    if same(root, &context.home) {
        return unknown("the repository root is the home directory");
    }
    if let Some(reason) = wrong_folder(root) {
        return unknown(reason);
    }
    match trust.map(|t| &t.state) {
        Some(TrustState::Trusted) => None,
        Some(TrustState::NotTrusted) => Some(TrustGap {
            reason: "the folder is not trusted",
            refused: true,
        }),
        Some(TrustState::NotRecorded) => unknown("no trust record for this repository root"),
        _ => unknown("the trust record was not checked"),
    }
}

/// The status and note for entries that wait for folder trust, when this layer's do.
fn waiting(
    fact: &SettingsKeyFact,
    layer: &str,
    item: &str,
    gap: Option<&TrustGap>,
) -> Option<(ReadingStatus, String)> {
    let needs = fact.needs_trust()?;
    let gap = gap?;
    let names = |layers: &[SourceLayer]| layers.iter().any(|l| layer_name(*l) == layer);
    let (status, why) = if names(needs.layers()) {
        if gap.refused {
            (
                ReadingStatus::Unread,
                format!("not applied from {layer}: {}", gap.reason),
            )
        } else {
            (
                ReadingStatus::NotDecided,
                format!("waits for folder trust: {}", gap.reason),
            )
        }
    } else if names(needs.if_repository_supplied()) {
        (
            ReadingStatus::NotDecided,
            format!(
                "{}; the {layer} file's rules wait for folder trust, or for a git check that \
                 usher does not run",
                gap.reason
            ),
        )
    } else {
        return None;
    };
    Some((status, format!("{why}; knowledge item {item}")))
}

/// Decides one listed key over the layers that set it.
fn decide(
    key: &Listed<'_>,
    found: &[Occurrence<'_>],
    unplaced: &[&Layer<'_>],
    context: &LaunchContext,
    gap: Option<&TrustGap>,
    rows: &mut Vec<Row>,
) {
    let fact = key.fact;
    let segments: Vec<String> = key.segments.iter().map(|s| (*s).to_string()).collect();
    let shown = |value: &Value| (!fact.sensitive()).then(|| value.clone());

    // Sensitive objects list their children by name only.
    if fact.sensitive() && fact.merge() == MergeKind::ObjectMerge {
        for occurrence in found {
            let mut path = segments.clone();
            if let Value::Object(object) = occurrence.value {
                for (name, inner) in object {
                    path.push(name.clone());
                    leaf(inner, &mut path, occurrence.layer, rows, SENSITIVE_CHILD);
                    path.pop();
                }
            } else {
                leaf(
                    occurrence.value,
                    &mut path,
                    occurrence.layer,
                    rows,
                    SENSITIVE_CHILD,
                );
            }
        }
        return;
    }

    let mut deciding: Vec<&Occurrence<'_>> = Vec::new();
    // The highest row, by place, whose value knowledge says its layer does not apply.
    let mut ignored: Option<(usize, String)> = None;
    // A managed source whose unlisted value the harness reads as a value of its own.
    let mut replaced: Option<(usize, String)> = None;
    for occurrence in found {
        let layer = occurrence.layer;
        // The managed settings page: a `null` removes the key, so it is no entry.
        if layer.name == "managed" && occurrence.value.is_null() {
            continue;
        }
        if !matches!(layer.role, Role::Decides) {
            let note = format!(
                "not read from {}; knowledge item {}",
                layer.name, layer.item_id
            );
            unread(
                &segments,
                occurrence,
                fact,
                ReadingStatus::Unread,
                note,
                rows,
            );
        } else if !in_scope(fact, layer.name) {
            let note = format!(
                "not read from {} for this key; knowledge item {}",
                layer.name,
                key.item.id()
            );
            unread(
                &segments,
                occurrence,
                fact,
                ReadingStatus::Unread,
                note,
                rows,
            );
        } else if !listed_value(fact, occurrence.value) {
            let reads_as = (layer.name == "managed")
                .then(|| fact.managed_invalid_reads_as())
                .flatten();
            let applied = match reads_as {
                Some(value) => {
                    replaced = Some((
                        layer.place,
                        format!(
                            "shadowed by {} ({}): its value is not listed and reads as {value}",
                            layer.name,
                            layer.path.display()
                        ),
                    ));
                    format!("reads as {value}")
                }
                None => format!("not applied from {}", layer.name),
            };
            let note = format!(
                "not a listed value; {applied}; knowledge item {}",
                key.item.id()
            );
            unread(
                &segments,
                occurrence,
                fact,
                ReadingStatus::Unread,
                note,
                rows,
            );
        } else if let Some((status, note)) = waiting(fact, layer.name, key.item.id(), gap) {
            unread(&segments, occurrence, fact, status, note, rows);
        } else if let Some(value) = ignored_value(fact, layer.name, occurrence.value) {
            let note = format!(
                "not applied from {}; knowledge item {}",
                layer.name,
                key.item.id()
            );
            unread(
                &segments,
                occurrence,
                fact,
                ReadingStatus::Unread,
                note,
                rows,
            );
            if ignored
                .as_ref()
                .is_none_or(|(place, _)| layer.place < *place)
            {
                ignored = Some((layer.place, format!("{value} in {}", layer.name)));
            }
        } else {
            deciding.push(occurrence);
        }
    }
    let Some(best) = deciding.first().map(|o| o.layer.place) else {
        return;
    };

    if let Some(overrides) = fact.overrides()
        && context.set_variables.contains(overrides.variable())
    {
        for occurrence in &deciding {
            rows.push(row(
                segments.clone(),
                occurrence.layer,
                ReadingStatus::OverriddenByEnvironment,
                None,
                None,
                Some(format!("{} present", overrides.variable())),
            ));
        }
        return;
    }

    if fact.merge() == MergeKind::Scalar
        && let Some((place, note)) = &replaced
        && *place < best
    {
        for occurrence in &deciding {
            rows.push(row(
                segments.clone(),
                occurrence.layer,
                ReadingStatus::Shadowed,
                None,
                shown(occurrence.value),
                Some(note.clone()),
            ));
        }
        return;
    }

    // A layer that cannot be read blocks every scalar below it. A layer the listing cannot
    // place whose file was read blocks only the keys its file holds, since that file shows
    // what it sets.
    if fact.merge() == MergeKind::Scalar
        && let Some(note) = unplaced.iter().find_map(|layer| {
            if layer.place >= best || !in_scope(fact, layer.name) {
                return None;
            }
            match (&layer.role, &layer.object) {
                (_, None) => Some(format!("{} file could not be read", layer.name)),
                (Role::Unknown(reason), Some(object)) if holds_path(object, &key.segments) => {
                    Some(format!("{} not placed: {reason}", layer.name))
                }
                _ => None,
            }
        })
    {
        for occurrence in &deciding {
            rows.push(row(
                segments.clone(),
                occurrence.layer,
                ReadingStatus::NotDecided,
                None,
                shown(occurrence.value),
                Some(note.clone()),
            ));
        }
        return;
    }

    // With no row above an ignored one, nothing states what the harness applies instead.
    if fact.merge() == MergeKind::Scalar
        && let Some((place, what)) = &ignored
        && *place < best
    {
        for occurrence in &deciding {
            rows.push(row(
                segments.clone(),
                occurrence.layer,
                ReadingStatus::NotDecided,
                None,
                shown(occurrence.value),
                Some(format!(
                    "{what} is not applied; what applies instead is not stated"
                )),
            ));
        }
        return;
    }

    // The winning file may be skipped whole, so neither it nor what is below is decided.
    if fact.merge() == MergeKind::Scalar
        && let Some(note) = deciding.first().and_then(|o| o.layer.doubt.as_ref())
    {
        for occurrence in &deciding {
            rows.push(row(
                segments.clone(),
                occurrence.layer,
                ReadingStatus::NotDecided,
                None,
                shown(occurrence.value),
                Some(note.clone()),
            ));
        }
        return;
    }

    match fact.merge() {
        MergeKind::Scalar => {
            for (index, occurrence) in deciding.iter().enumerate() {
                let (status, value, note) = if index == 0 {
                    (
                        ReadingStatus::InEffect,
                        shown(occurrence.value),
                        fact.sensitive()
                            .then(|| "value not read (sensitive)".to_string()),
                    )
                } else {
                    let winner = deciding[0];
                    (
                        ReadingStatus::Shadowed,
                        shown(occurrence.value),
                        Some(format!(
                            "shadowed by {} ({})",
                            winner.layer.name,
                            winner.layer.path.display()
                        )),
                    )
                };
                rows.push(row(
                    segments.clone(),
                    occurrence.layer,
                    status,
                    None,
                    value,
                    note,
                ));
            }
        }
        MergeKind::ListMerge => {
            let broken = broken_note(fact, unplaced, "; more entries may apply");
            let mut seen: Vec<(&Value, &str)> = Vec::new();
            for occurrence in &deciding {
                if let Some(note) = &occurrence.layer.doubt {
                    let status = ReadingStatus::NotDecided;
                    unread(&segments, occurrence, fact, status, note.clone(), rows);
                    continue;
                }
                let Value::Array(entries) = occurrence.value else {
                    rows.push(row(
                        segments.clone(),
                        occurrence.layer,
                        ReadingStatus::NotDecided,
                        None,
                        None,
                        Some("value is not an array".to_string()),
                    ));
                    continue;
                };
                for (index, entry) in entries.iter().enumerate() {
                    let position = u32::try_from(index).unwrap_or(u32::MAX);
                    if fact.sensitive() {
                        rows.push(row(
                            segments.clone(),
                            occurrence.layer,
                            ReadingStatus::InEffect,
                            Some(position),
                            None,
                            Some("value not read (sensitive)".to_string()),
                        ));
                        continue;
                    }
                    let also = seen
                        .iter()
                        .find(|(value, layer)| *value == entry && *layer != occurrence.layer.name)
                        .map(|(_, layer)| format!("also set in {layer}"));
                    if also.is_none() {
                        seen.push((entry, occurrence.layer.name));
                    }
                    let note = match (also, &broken) {
                        (Some(also), Some(broken)) => Some(format!("{also}; {broken}")),
                        (Some(note), None) => Some(note),
                        (None, Some(broken)) => Some(broken.clone()),
                        (None, None) => None,
                    };
                    rows.push(row(
                        segments.clone(),
                        occurrence.layer,
                        ReadingStatus::InEffect,
                        Some(position),
                        Some(entry.clone()),
                        note,
                    ));
                }
            }
        }
        MergeKind::OwnRule => {
            let note = match broken_note(fact, unplaced, "") {
                Some(broken) => format!("own merge rule; {broken}"),
                None => "own merge rule".to_string(),
            };
            for occurrence in &deciding {
                rows.push(row(
                    segments.clone(),
                    occurrence.layer,
                    ReadingStatus::NotDecided,
                    None,
                    shown(occurrence.value),
                    Some(
                        occurrence
                            .layer
                            .doubt
                            .clone()
                            .unwrap_or_else(|| note.clone()),
                    ),
                ));
            }
        }
        _ => {
            for occurrence in &deciding {
                rows.push(row(
                    segments.clone(),
                    occurrence.layer,
                    ReadingStatus::NotDecided,
                    None,
                    None,
                    Some("object merge not decided".to_string()),
                ));
            }
        }
    }
}

/// The note for a key whose scopes include a layer whose file could not be read: each such
/// layer is named, in stack order, with `suffix` after the last. Rank plays no part, since
/// entries from every layer apply.
fn broken_note(fact: &SettingsKeyFact, unplaced: &[&Layer<'_>], suffix: &str) -> Option<String> {
    let names: Vec<String> = unplaced
        .iter()
        .filter(|layer| layer.unreadable.is_some() && in_scope(fact, layer.name))
        .map(|layer| format!("{} file could not be read", layer.name))
        .collect();
    (!names.is_empty()).then(|| format!("{}{suffix}", names.join("; ")))
}

/// A reading of a key whose layer takes no part in deciding it, or is not decided. A list key keeps one
/// row per entry; a value shows only for a readable key that is not sensitive.
fn unread(
    segments: &[String],
    occurrence: &Occurrence<'_>,
    fact: &SettingsKeyFact,
    status: ReadingStatus,
    note: String,
    rows: &mut Vec<Row>,
) {
    let shown = |value: &Value| (!fact.sensitive()).then(|| value.clone());
    match occurrence.value {
        Value::Array(entries) if fact.merge() == MergeKind::ListMerge => {
            for (index, entry) in entries.iter().enumerate() {
                rows.push(row(
                    segments.to_vec(),
                    occurrence.layer,
                    status,
                    Some(u32::try_from(index).unwrap_or(u32::MAX)),
                    shown(entry),
                    Some(note.clone()),
                ));
            }
        }
        value => rows.push(row(
            segments.to_vec(),
            occurrence.layer,
            status,
            None,
            shown(value),
            Some(note),
        )),
    }
}

/// The largest global state file the trust reading opens.
const STATE_LIMIT: u64 = 64 * 1024 * 1024;

/// Whether the repository root's trust dialog was accepted. `None` outside a repository or
/// when knowledge names no trust key for this version. Only that one field of the record is
/// kept, and the file is never written.
fn trust(
    knowledge: &KnowledgeFile,
    installed: Option<&Version>,
    context: &LaunchContext,
) -> Option<TrustReading> {
    let root = context.repo.as_ref()?;
    let key = knowledge
        .items_for(HARNESS, installed?)
        .find(|item| item.id() == "claude-code.trust-key")?
        .keys()
        .first()?;
    let source_path = context.global_state_dir.join(".claude.json");
    let found = match wrong_folder(root) {
        Some(reason) => Err(reason.to_string()),
        None => record(&source_path, root, key),
    };
    let (state, note) = match found {
        Ok(Some(true)) => (TrustState::Trusted, None),
        Ok(Some(false)) => (TrustState::NotTrusted, None),
        Ok(None) => (
            TrustState::NotRecorded,
            Some("no record for this root; a parent folder's record is not looked for".to_string()),
        ),
        Err(why) => (TrustState::NotChecked, Some(why)),
    };
    Some(TrustReading {
        root: root.clone(),
        state,
        source_path,
        note,
    })
}

/// The one trust field of `root`'s record. The reason for a failure never quotes the file.
fn record(path: &Path, root: &Path, key: &str) -> Result<Option<bool>, String> {
    let unread = |why: std::io::Error| format!("the state file cannot be read: {}", why.kind());
    // One descriptor for the check and the read; no wait on a pipe. A link is followed.
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        nix::fcntl::OFlag::O_NONBLOCK.bits(),
    );
    let file = options.open(path).map_err(unread)?;
    if !file.metadata().map_err(unread)?.is_file() {
        return Err("the state file is not a regular file".to_string());
    }
    let mut bytes = Vec::new();
    file.take(STATE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(unread)?;
    if bytes.len() as u64 > STATE_LIMIT {
        return Err("the state file is larger than 64 MiB".to_string());
    }
    let state: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "the state file is not valid JSON".to_string())?;
    let found = root
        .to_str()
        .and_then(|root| state.get("projects")?.get(root)?.get(key));
    match found {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| "the trust key is not true or false".to_string()),
    }
}
