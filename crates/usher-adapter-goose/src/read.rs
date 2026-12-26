//! The reader. goose stacks its files (`crates/goose/src/config/base.rs` at 250d77de):
//! the system file, then each file `GOOSE_ADDITIONAL_CONFIG_FILES` names, then the user
//! file, later over earlier. `extensions` and `providers` merge per entry and per field;
//! every other top-level key is replaced whole. A variable named like a top-level key, in
//! upper case, beats every file.
//!
//! The order and the two extra file locations are stated here, in code.
//!
//! Values are kept only for keys knowledge marks readable and not sensitive (AD-8). No
//! variable's value is shown, except that file paths taken from the folder and file-list
//! variables appear as locations. goose's secrets file and keyring are not opened.
//! Nothing is written and no process is started.
//!
//! Two ways to reach a secrets file are not covered: a link swapped between the open
//! and the name check, and a hard link with another name to a `secrets.yaml` outside
//! the user config folder.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use nix::fcntl::OFlag;
use serde_json::Value;
use usher_core::{
    NotObserved, ReadingMethod, ReadingStatus, SettingReading, SettingsMap, UsherError,
};
use usher_knowledge::{KnowledgeFile, SettingsKeyFact, Version};

use crate::{
    HARNESS,
    yaml::{self, Node},
};

/// The environment being mapped. It has no `Debug`, so its values cannot be printed
/// by accident.
#[derive(Clone, Default)]
pub struct GooseEnvironment {
    /// The variables goose would be started with, `HOME` included.
    pub variables: BTreeMap<String, String>,
    /// The system config file.
    pub system_file: PathBuf,
}

const CONFIG_FILE: &str = "config.yaml";
const SECRETS_FILE: &str = "secrets.yaml";
/// The largest config file that is read.
const FILE_LIMIT: u64 = 1024 * 1024;
/// The top-level keys whose entries merge across files.
const MERGED: [&str; 2] = ["extensions", "providers"];
/// The fields of an extension entry whose contents show by name only.
const NAME_ONLY_FIELDS: [&str; 3] = ["env", "envs", "headers"];
const PREFIX: &str = "GOOSE_";
/// The names of goose's built-in extension entries: `PLATFORM_EXTENSIONS` in
/// `crates/goose/src/agents/platform_extensions/mod.rs` at 250d77de, the ones behind a
/// build feature included, and `skills`, which 1.59.1 also prints. On load goose rewrites
/// such an entry unless it matches its own definition, keeping only a boolean `enabled`
/// (`config/migrations.rs`).
const BUILT_IN_EXTENSIONS: [&str; 12] = [
    "analyze",
    "apps",
    "chatrecall",
    "code_execution",
    "developer",
    "extensionmanager",
    "scheduler",
    "skills",
    "summarize",
    "summon",
    "todo",
    "tom",
];

const UNLISTED: &str = "value not read: usher's knowledge does not list this key";
const SENSITIVE: &str = "value not read: the key is marked sensitive";
const NAME_ONLY: &str = "value not read: env and headers entries show by name only";
const HOLDS_TABLE: &str = "value not read: the value holds a table";
const DIFFERS: &str = "value not read: goose may read it differently";
const REWRITTEN: &str = "goose rewrites its built-in extension entries on load";
const UNSETTLED: &str = "which provider and model goose uses is not settled";
const DOUBTFUL: &str = "usher cannot tell whether goose loads this provider entry";
const SECRETS: &str = "is goose's secrets file; not opened";
const NAMED_SECRETS: &str = "is named like a secrets file; not opened";

/// The rank of a row that comes from a variable: above every file.
const ENVIRONMENT: usize = usize::MAX;

/// Why a file was not read, and whether goose would load it all the same. One that goose
/// loads may override every file below it.
struct Unread {
    reason: String,
    goose_loads: bool,
}

impl Unread {
    fn loaded_by_goose(reason: &str) -> Self {
        Unread {
            reason: reason.to_string(),
            goose_loads: true,
        }
    }

    fn skipped_by_goose(reason: &str) -> Self {
        Unread {
            reason: reason.to_string(),
            goose_loads: false,
        }
    }
}

/// One file that was read.
struct Layer {
    name: &'static str,
    path: PathBuf,
    table: Vec<(String, Node)>,
}

/// Rebuilds the settings map goose would load in `environment`.
///
/// # Errors
///
/// Neither an absolute `GOOSE_PATH_ROOT`, `XDG_CONFIG_HOME` nor `HOME` places the user
/// config folder.
pub fn map_goose(
    knowledge: &KnowledgeFile,
    harness_version: &str,
    environment: &GooseEnvironment,
) -> Result<SettingsMap, UsherError> {
    let variables = &environment.variables;
    let folder = config_folder(variables)?;
    let secrets = folder.join(SECRETS_FILE);

    let mut files = vec![("system", environment.system_file.clone())];
    if let Some(list) = variables.get("GOOSE_ADDITIONAL_CONFIG_FILES") {
        for (index, part) in list.split(':').enumerate() {
            if part.is_empty() {
                continue;
            }
            let mut path = PathBuf::from(part);
            // A relative part is not echoed; its place in the list names it.
            if path.is_relative() {
                path = PathBuf::from(format!("entry {}", index + 1));
            }
            files.push(("additional", path));
        }
    }
    files.push(("user", folder.join(CONFIG_FILE)));

    let mut not_observed = vec![
        NotObserved::CommandLine,
        // goose adds its own extension entries each time it loads.
        NotObserved::DefaultNotRead("extensions".to_string()),
    ];
    let mut layers = Vec::new();
    // The layers under the highest unread file goose loads: how many, and that file.
    let mut blocked: Option<(usize, PathBuf)> = None;
    for (name, path) in files {
        // goose would resolve it against the folder it starts in, which is not known here.
        let found = if path.is_relative() {
            Err(Unread::loaded_by_goose(
                "is a relative path, so usher cannot place it",
            ))
        } else {
            read(&path, &secrets)
        };
        match found {
            Ok(Some(table)) => layers.push(Layer { name, path, table }),
            // goose passes over a file that is not there.
            Ok(None) => {}
            Err(unread) => {
                if unread.goose_loads {
                    blocked = Some((layers.len(), path.clone()));
                }
                not_observed.push(NotObserved::FileNotRead {
                    layer: name.to_string(),
                    path,
                    reason: unread.reason,
                });
            }
        }
    }

    let version = Version::parse(harness_version).ok();
    let listed: Vec<&SettingsKeyFact> = match &version {
        Some(version) => knowledge
            .items_for(HARNESS, version)
            .filter_map(|item| item.settings_key())
            .collect(),
        None => Vec::new(),
    };

    let settled = settled_provider(variables, &layers, &listed, blocked.is_some());
    let overrides = overrides(variables, &layers, &listed, settled.as_deref());
    let owned = owned(&layers);
    let mut rows: Vec<(String, usize, SettingReading)> = Vec::new();
    for (rank, layer) in layers.iter().enumerate() {
        // A credential key and a listed key are one row each: no name inside them shows.
        let stop = |path: &[String]| {
            path.last()
                .is_some_and(|name| KnowledgeFile::is_credential_key(name))
                || listed
                    .iter()
                    .any(|fact| fact.key().split('.').eq(path.iter().map(String::as_str)))
        };
        for (path, node) in leaves(&layer.table, &stop) {
            let key = print_path(&path);
            let top = path.first().map(String::as_str).unwrap_or_default();
            let overridden = variables.contains_key(&top.to_uppercase())
                || overrides.iter().any(|over| over.key == key);
            let in_effect = if merged_empty_table(&path, node) {
                !replaced_above(&layers, &path, rank)
            } else {
                (1..=path.len()).any(|end| {
                    path.get(..end)
                        .is_some_and(|prefix| owned.contains(&(prefix.to_vec(), rank)))
                }) || (matches!(node, Node::Table(_))
                    && owned
                        .iter()
                        .any(|(unit, at)| *at == rank && unit.starts_with(&path)))
            };
            let (value, mut note) = match shown(&path, node, &listed) {
                Ok(value) => (Some(value), None),
                Err(why) => (None, Some(why.to_string())),
            };
            let above = blocked
                .as_ref()
                .filter(|(below, _)| rank < *below)
                .map(|(_, path)| path);
            let status = if overridden {
                ReadingStatus::OverriddenByEnvironment
            } else if !in_effect {
                ReadingStatus::Shadowed
            } else if let Some(unread) = above {
                let why = format!("{} was not read and may override this", unread.display());
                note = Some(match note {
                    Some(note) => format!("{note}; {why}"),
                    None => why,
                });
                ReadingStatus::NotDecided
            } else if value.is_none() {
                ReadingStatus::ValueNotRead
            } else {
                ReadingStatus::InEffect
            };
            let (status, note) = decided(
                (&path, node),
                (status, note),
                settled.as_deref(),
                variables,
                &layers,
                &owned,
            );
            let reading = SettingReading {
                key: key.clone(),
                layer: layer.name.to_string(),
                source_path: layer.path.clone(),
                method: ReadingMethod::Rebuilt,
                status,
                entry_index: None,
                value,
                note,
            };
            rows.push((key, rank, reading));
        }
    }
    for over in overrides {
        let reading = SettingReading {
            key: over.key.clone(),
            layer: "environment".to_string(),
            source_path: PathBuf::new(),
            method: ReadingMethod::Rebuilt,
            status: if over.wins {
                ReadingStatus::InEffect
            } else {
                ReadingStatus::Shadowed
            },
            entry_index: None,
            value: None,
            note: Some(format!("{} present; its value is not shown", over.variable)),
        };
        rows.push((over.key, ENVIRONMENT, reading));
    }
    // By key, then from the highest layer down; a winning variable before a losing one.
    rows.sort_by(|a, b| {
        (&a.0, b.1, a.2.status != ReadingStatus::InEffect).cmp(&(
            &b.0,
            a.1,
            b.2.status != ReadingStatus::InEffect,
        ))
    });

    let mode_in_a_file = layers
        .iter()
        .any(|layer| layer.table.iter().any(|(name, _)| name == "GOOSE_MODE"));
    if !mode_in_a_file && !variables.contains_key("GOOSE_MODE") {
        not_observed.push(NotObserved::DefaultNotRead("GOOSE_MODE".to_string()));
    }

    Ok(SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: version.map(|_| harness_version.to_string()),
        readings: rows.into_iter().map(|row| row.2).collect(),
        skipped_layers: Vec::new(),
        not_observed,
        trust: None,
        loaded_skills: Vec::new(),
    })
}

/// The folder goose keeps its user config in. Each variable counts only when absolute.
fn config_folder(variables: &BTreeMap<String, String>) -> Result<PathBuf, UsherError> {
    let absolute = |name: &str| {
        variables
            .get(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("GOOSE_PATH_ROOT")
        .map(|root| root.join("config"))
        .or_else(|| absolute("XDG_CONFIG_HOME").map(|folder| folder.join("goose")))
        .or_else(|| absolute("HOME").map(|home| home.join(".config/goose")))
        .ok_or_else(|| {
            UsherError::new(
                "map goose's settings",
                "a variable places the user config folder",
                "HOME is not set to an absolute path",
                "pass the HOME goose would be started with",
            )
        })
}

/// Whether two paths reach the same file, by metadata alone.
fn same_file(one: &fs::Metadata, other: &Path) -> bool {
    fs::metadata(other).is_ok_and(|other| (other.dev(), other.ino()) == (one.dev(), one.ino()))
}

/// Refuses goose's secrets file, and any file that is or links to one by name.
fn refuse_secrets(path: &Path, found: &fs::Metadata, secrets: &Path) -> Result<(), Unread> {
    if same_file(found, secrets) {
        return Err(Unread::loaded_by_goose(SECRETS));
    }
    let named = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(SECRETS_FILE))
    };
    if named(path) || fs::canonicalize(path).is_ok_and(|target| named(&target)) {
        return Err(Unread::loaded_by_goose(NAMED_SECRETS));
    }
    Ok(())
}

/// The top-level table of one file, `None` when there is no file, or why it was not read.
fn read(path: &Path, secrets: &Path) -> Result<Option<Vec<(String, Node)>>, Unread> {
    // goose runs as the same user, so what cannot be read here it cannot read either.
    let cannot =
        |why: io::Error| Unread::skipped_by_goose(&format!("cannot be read: {}", why.kind()));
    let regular = |found: &fs::Metadata| {
        if found.is_file() {
            return Ok(());
        }
        Err(Unread {
            reason: "is not a regular file".to_string(),
            goose_loads: !found.is_dir(),
        })
    };
    // Looked at before the open, so that neither a secrets file nor a pipe is opened.
    match fs::metadata(path) {
        Ok(found) => {
            refuse_secrets(path, &found, secrets)?;
            regular(&found)?;
        }
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(cannot(why)),
    }
    // Opened once, without waiting on a pipe; links are followed, as goose follows them.
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(OFlag::O_NONBLOCK.bits())
        .open(path)
    {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(cannot(why)),
    };
    // Checked again on what was opened. A link's target name can only be read from the
    // path, so a link swapped between the open and this check could still pass the name
    // test; goose's own secrets file is excluded by identity on the open handle.
    let found = file.metadata().map_err(cannot)?;
    refuse_secrets(path, &found, secrets)?;
    regular(&found)?;
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(Unread::loaded_by_goose("is larger than 1 MiB"));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| Unread::skipped_by_goose("is not UTF-8 text"))?;
    yaml::parse(&text).map(Some).map_err(|reason| Unread {
        reason: reason.to_string(),
        goose_loads: yaml::goose_loads(reason),
    })
}

/// Whether a leaf is an empty table that goose merges into rather than replaces with.
fn merged_empty_table(path: &[String], node: &Node) -> bool {
    matches!(node, Node::Table(table) if table.is_empty())
        && path.len() <= 2
        && path
            .first()
            .is_some_and(|top| MERGED.contains(&top.as_str()))
}

/// Whether a higher file puts something other than a table on the way to `path`.
fn replaced_above(layers: &[Layer], path: &[String], rank: usize) -> bool {
    layers.iter().skip(rank + 1).any(|layer| {
        let mut table = &layer.table;
        for segment in path {
            match table.iter().find(|(name, _)| name == segment) {
                Some((_, Node::Table(inner))) => table = inner,
                Some(_) => return true,
                None => break,
            }
        }
        false
    })
}

/// Every value of a file that is not a table with entries, with its key path.
fn leaves<'a>(
    table: &'a [(String, Node)],
    stop: &dyn Fn(&[String]) -> bool,
) -> Vec<(Vec<String>, &'a Node)> {
    fn walk<'a>(
        path: &mut Vec<String>,
        node: &'a Node,
        stop: &dyn Fn(&[String]) -> bool,
        out: &mut Vec<(Vec<String>, &'a Node)>,
    ) {
        match node {
            Node::Table(table) if !table.is_empty() && !stop(path) => {
                for (name, child) in table {
                    path.push(name.clone());
                    walk(path, child, stop, out);
                    path.pop();
                }
            }
            _ => out.push((path.clone(), node)),
        }
    }
    let mut out = Vec::new();
    for (name, node) in table {
        walk(&mut vec![name.clone()], node, stop, &mut out);
    }
    out
}

/// What the merged config takes from which file: each path prefix with the rank of the
/// file that supplies everything under it.
fn owned(layers: &[Layer]) -> BTreeSet<(Vec<String>, usize)> {
    /// A part of the merged config: one file's value whole, or parts merged by name.
    enum Part {
        Whole(usize),
        Merged(BTreeMap<String, Part>),
    }
    /// Merges `node` into `part`, `levels` tables deep; below that a value is replaced.
    fn merge(part: &mut Part, node: &Node, rank: usize, levels: usize) {
        match (part, node) {
            (Part::Merged(parts), Node::Table(table)) if levels > 0 => {
                for (name, child) in table {
                    match parts.get_mut(name) {
                        Some(part) => merge(part, child, rank, levels - 1),
                        None => {
                            parts.insert(name.clone(), place(child, rank, levels - 1));
                        }
                    }
                }
            }
            (part, node) => *part = place(node, rank, levels),
        }
    }
    fn place(node: &Node, rank: usize, levels: usize) -> Part {
        match node {
            Node::Table(_) if levels > 0 => {
                let mut part = Part::Merged(BTreeMap::new());
                merge(&mut part, node, rank, levels);
                part
            }
            _ => Part::Whole(rank),
        }
    }
    fn collect(path: &mut Vec<String>, part: &Part, out: &mut BTreeSet<(Vec<String>, usize)>) {
        match part {
            Part::Whole(rank) => {
                out.insert((path.clone(), *rank));
            }
            Part::Merged(parts) => {
                for (name, part) in parts {
                    path.push(name.clone());
                    collect(path, part, out);
                    path.pop();
                }
            }
        }
    }

    let mut top: BTreeMap<String, Part> = BTreeMap::new();
    for (rank, layer) in layers.iter().enumerate() {
        for (name, node) in &layer.table {
            // Entries, then their fields.
            let levels = if MERGED.contains(&name.as_str()) {
                2
            } else {
                0
            };
            match top.get_mut(name) {
                Some(part) => merge(part, node, rank, levels),
                None => {
                    top.insert(name.clone(), place(node, rank, levels));
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    collect(&mut Vec::new(), &Part::Merged(top), &mut out);
    out
}

/// The value of a file leaf when it may be shown, or why not.
fn shown(path: &[String], node: &Node, listed: &[&SettingsKeyFact]) -> Result<Value, &'static str> {
    if path
        .iter()
        .any(|name| KnowledgeFile::is_credential_key(name))
    {
        return Err(SENSITIVE);
    }
    let fact = listed
        .iter()
        .find(|fact| fact.key().split('.').eq(path.iter().map(String::as_str)))
        .ok_or(UNLISTED)?;
    // Name only even when knowledge lists the entry.
    if matches!(
        path,
        [top, _, field, ..] if top == "extensions" && NAME_ONLY_FIELDS.contains(&field.as_str())
    ) {
        return Err(NAME_ONLY);
    }
    if fact.sensitive() {
        return Err(SENSITIVE);
    }
    match node {
        Node::Scalar(value) => value.clone().ok_or(DIFFERS),
        Node::List(items) => items
            .iter()
            .map(|item| match item {
                Node::Scalar(value) => value.clone().ok_or(DIFFERS),
                _ => Err(HOLDS_TABLE),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Node::Table(table) if table.is_empty() => Ok(Value::Object(Default::default())),
        Node::Table(_) => Err(HOLDS_TABLE),
    }
}

/// One variable at the setting it decides.
struct Override {
    key: String,
    variable: String,
    wins: bool,
}

/// The rows the variables give. A variable that neither is goose's own nor names a key
/// gets none.
fn overrides(
    variables: &BTreeMap<String, String>,
    layers: &[Layer],
    listed: &[&SettingsKeyFact],
    settled: Option<&str>,
) -> Vec<Override> {
    let file_keys = layers
        .iter()
        .flat_map(|layer| layer.table.iter().map(|(name, _)| name.as_str()));
    let listed_keys = listed
        .iter()
        .map(|fact| fact.key())
        .filter(|key| !key.contains('.'));
    let keys: BTreeSet<&str> = file_keys.chain(listed_keys).collect();

    // key, variable, whether it wins
    let mut found: BTreeMap<(String, String), bool> = BTreeMap::new();
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    for key in keys {
        let variable = key.to_uppercase();
        if let Some((variable, _)) = variables.get_key_value(&variable) {
            found.insert((print_path(&[key.to_string()]), variable.clone()), true);
            taken.insert(variable);
        }
    }

    // goose reads GOOSE_PROVIDER before it looks `active_provider` up at all, and
    // GOOSE_MODEL before the active provider's `model`
    // (`crates/goose/src/config/providers.rs` at 250d77de).
    if variables.contains_key("GOOSE_PROVIDER") {
        for ((key, _), wins) in &mut found {
            if key == "active_provider" {
                *wins = false;
            }
        }
        found.insert(
            ("active_provider".to_string(), "GOOSE_PROVIDER".to_string()),
            true,
        );
        taken.insert("GOOSE_PROVIDER");
    }
    if variables.contains_key("GOOSE_MODEL") {
        // A row is put under a provider only when a file names that provider, so that no
        // variable's value can appear inside a key.
        let key = settled.filter(|name| has_entry(layers, name)).map(|name| {
            print_path(&[
                "providers".to_string(),
                name.to_string(),
                "model".to_string(),
            ])
        });
        if let Some(key) = key {
            found.insert((key, "GOOSE_MODEL".to_string()), true);
            taken.insert("GOOSE_MODEL");
        }
    }

    for variable in variables.keys() {
        if variable.starts_with(PREFIX) && !taken.contains(variable.as_str()) {
            found.insert(
                (print_path(std::slice::from_ref(variable)), variable.clone()),
                true,
            );
        }
    }
    found
        .into_iter()
        .map(|((key, variable), wins)| Override {
            key,
            variable,
            wins,
        })
        .collect()
}

/// The value the highest file that sets a top-level `key` gives it.
fn highest<'a>(layers: &'a [Layer], key: &str) -> Option<&'a Node> {
    layers
        .iter()
        .rev()
        .find_map(|layer| child(&layer.table, key))
}

/// The value one table gives a name.
fn child<'a>(table: &'a [(String, Node)], name: &str) -> Option<&'a Node> {
    table
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, node)| node)
}

/// The provider, when the files alone settle it: every file goose loads was read, no
/// variable chooses it or replaces the providers table, and the deciding key holds a string that may be shown. goose
/// looks at `active_provider`, then at the old `GOOSE_PROVIDER` key
/// (`config/providers.rs` at 250d77de).
fn settled_provider(
    variables: &BTreeMap<String, String>,
    layers: &[Layer],
    listed: &[&SettingsKeyFact],
    unread: bool,
) -> Option<String> {
    let chosen = ["GOOSE_PROVIDER", "ACTIVE_PROVIDER", "PROVIDERS"]
        .iter()
        .any(|variable| variables.contains_key(*variable));
    if unread || chosen {
        return None;
    }
    let (key, node) = ["active_provider", "GOOSE_PROVIDER"]
        .iter()
        .find_map(|key| highest(layers, key).map(|node| (*key, node)))?;
    match shown(&[key.to_string()], node, listed) {
        Ok(Value::String(name)) => Some(name),
        _ => None,
    }
}

/// What goose makes of one provider's merged entry.
#[derive(Clone, Copy)]
enum Entry {
    /// goose loads no model from it, so the old `GOOSE_MODEL` key still applies.
    NoModel,
    Model,
    /// goose may drop it, or usher cannot tell what goose reads.
    Doubtful,
}

/// The entry as goose would merge it. goose drops a whole entry over one wrong type in
/// `enabled`, `model` or `configured`, and reads a providers value given as a string as a
/// table (`config/providers.rs` and `config/base.rs` at 250d77de).
fn entry(layers: &[Layer], owned: &BTreeSet<(Vec<String>, usize)>, provider: &str) -> Entry {
    let mut found = Entry::NoModel;
    for (unit, rank) in owned {
        let mut names = unit.iter().map(String::as_str);
        if names.next() != Some("providers") {
            continue;
        }
        let Some(table) = layers
            .get(*rank)
            .and_then(|layer| child(&layer.table, "providers"))
        else {
            continue;
        };
        let Some(name) = names.next() else {
            if matches!(table, Node::Scalar(None | Some(Value::String(_)))) {
                return Entry::Doubtful;
            }
            continue;
        };
        let (true, Node::Table(entries)) = (name == provider, table) else {
            continue;
        };
        let Some(value) = child(entries, provider) else {
            continue;
        };
        let Some(field) = names.next() else {
            if matches!(value, Node::Scalar(None)) {
                return Entry::Doubtful;
            }
            continue;
        };
        let Node::Table(fields) = value else {
            continue;
        };
        match (field, child(fields, field)) {
            ("enabled" | "configured", Some(Node::Scalar(Some(Value::Bool(_))))) => {}
            ("model", Some(Node::Scalar(Some(Value::String(text))))) => {
                if !text.is_empty() {
                    found = Entry::Model;
                }
            }
            ("enabled" | "model" | "configured", _) => return Entry::Doubtful,
            _ => {}
        }
    }
    found
}

/// A file row's status once what the files alone cannot settle is taken into account:
/// the provider and model, goose's older keys and the entries goose rewrites.
fn decided(
    (path, node): (&[String], &Node),
    (status, note): (ReadingStatus, Option<String>),
    settled: Option<&str>,
    variables: &BTreeMap<String, String>,
    layers: &[Layer],
    owned: &BTreeSet<(Vec<String>, usize)>,
) -> (ReadingStatus, Option<String>) {
    use ReadingStatus::{NotDecided, OverriddenByEnvironment, Shadowed};
    // Neither is changed here, so a row a higher file shadows hints at nothing.
    if matches!(status, OverriddenByEnvironment | Shadowed) {
        return (status, note);
    }
    // Why a value is not read stays in front of what is added here.
    let with = |status: ReadingStatus, why: &str| {
        let base = note
            .as_deref()
            .filter(|note| note.starts_with("value not read"))
            .map(|note| note.split("; ").next().unwrap_or(note));
        let note = match base {
            Some(base) => format!("{base}; {why}"),
            None => why.to_string(),
        };
        (status, Some(note))
    };
    let set_by_variable = [
        "GOOSE_PROVIDER",
        "ACTIVE_PROVIDER",
        "PROVIDERS",
        "GOOSE_MODEL",
    ]
    .iter()
    .any(|variable| variables.contains_key(*variable));
    let names: Vec<&str> = path.iter().map(String::as_str).collect();
    match names.as_slice() {
        ["GOOSE_PROVIDER" | "GOOSE_MODEL"] if settled.is_none() => with(NotDecided, UNSETTLED),
        // Every provider's model alike, so none of them hints at what a variable holds.
        ["providers", _, "model"] if settled.is_none() && set_by_variable => {
            with(NotDecided, UNSETTLED)
        }
        ["GOOSE_PROVIDER"] if highest(layers, "active_provider").is_some() => {
            with(Shadowed, "active_provider decides instead")
        }
        ["providers", name, "model"] if matches!(entry(layers, owned, name), Entry::Doubtful) => {
            with(NotDecided, DOUBTFUL)
        }
        ["GOOSE_MODEL"] => match settled.map(|name| entry(layers, owned, name)) {
            Some(Entry::Model) => with(Shadowed, "the active provider's own model decides instead"),
            Some(Entry::Doubtful) => with(NotDecided, DOUBTFUL),
            Some(Entry::NoModel) | None => (status, note.clone()),
        },
        ["extensions", name, rest @ ..]
            if status != NotDecided
                && BUILT_IN_EXTENSIONS.contains(name)
                && !(rest == ["enabled"] && matches!(node, Node::Scalar(Some(Value::Bool(_))))) =>
        {
            with(NotDecided, REWRITTEN)
        }
        _ => (status, note.clone()),
    }
}

fn has_entry(layers: &[Layer], provider: &str) -> bool {
    layers.iter().any(|layer| {
        layer.table.iter().any(|(name, node)| {
            name == "providers"
                && matches!(node, Node::Table(entries) if entries.iter().any(|(entry, _)| entry == provider))
        })
    })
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
