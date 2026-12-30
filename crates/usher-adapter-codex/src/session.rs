//! Story 1.10, part B: the reduced copy of the codex home and the app-server read.
//!
//! codex's app server writes into its home, so it runs against a new private directory
//! that holds a rebuilt `config.toml` and nothing else. The rebuild is an allowlist of
//! keys, and a key with a closed set of values is kept only for a value of the set. The
//! rest is left out and named, and no comment is copied. Text a user typed into a kept
//! name or value is passed on. The server gets `PATH` and three directories of usher's
//! own. A run that is killed leaves its copy behind.

use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use nix::fcntl::OFlag;
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table, TableLike};
use usher_core::{
    AppServer, LoadedSkill, NotObserved, ReadingMethod, ReadingStatus, SettingReading, SettingsMap,
    TrustReading, TrustState, UsherError,
};
use usher_knowledge::{KnowledgeFile, Version};

use crate::{
    HARNESS, map_config_read_required,
    read::{layers, print_path, under},
};

/// One deadline for the whole exchange.
const DEADLINE: Duration = Duration::from_secs(20);
/// The largest config file usher reads.
const FILE_LIMIT: u64 = 1024 * 1024;
/// What every copy directory's name starts with.
const PREFIX: &str = "codex-read-";
const PROFILE: &str = "not given to codex by usher: codex refuses this key at start";
const LOWER: &str = "the user file sets this key and usher did not give it to codex; not decided";
const PLUGINS: &str = "usher turns plugins off for this read; not decided";
/// The layer types codex ranks below the user's file.
const BELOW_USER: [&str; 4] = ["mdm", "system", "packagedDefaults", "enterpriseManaged"];
const WITHHELD: &str = "not given to codex by usher; value not read";
/// A stand-in that lets codex accept a server entry whose transport was left out.
const STAND_IN_COMMAND: &str = "usher-withheld";
const STAND_IN_URL: &str = "https://withheld.invalid/";

/// A config file rebuilt from the allowlisted keys.
#[derive(Debug)]
pub struct ReducedConfig {
    /// The root markers codex will use: the file's, or codex's default. The error is the
    /// marker usher cannot carry.
    markers: Result<Vec<Marker>, String>,
    /// The file to give codex.
    pub text: String,
    /// The keys whose values codex was not given.
    pub left_out: Vec<String>,
}

/// What one codex map is read from.
#[derive(Debug)]
pub struct CodexRead<'a> {
    /// The installed codex version.
    pub harness_version: &'a str,
    /// The real codex home.
    pub codex_home: &'a Path,
    /// The directory to map.
    pub directory: &'a Path,
    /// Its repository root, when it has one.
    pub repo: Option<PathBuf>,
    /// Where the copy is made and removed.
    pub state_dir: &'a Path,
}

fn failed(check: &str, status: &str, next: &str) -> UsherError {
    UsherError::new("map codex", check, status, next)
}

/// What the copy does with one key.
enum Keep {
    Value,
    StandIn(&'static str),
    Leave,
    /// Left out and named as a whole, not by its keys.
    LeaveTable,
    Descend,
}

/// One root marker, as codex reads it.
#[derive(Debug, Clone)]
struct Marker {
    path: PathBuf,
    /// codex counts a `.git` directory only with a `HEAD`, for the exact name `.git`.
    needs_head: bool,
}

/// A marker that is plain names joined by `/`, which codex and usher read the same way.
/// Any other spelling goes through codex's own path rules, which usher does not copy.
fn marker(written: &str) -> Option<Marker> {
    // codex expands a leading `~` to a home directory.
    if written.starts_with('~') {
        return None;
    }
    let parts: Option<Vec<&str>> = Path::new(written)
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let parts = parts?;
    // The names usher uses in its private directory, in any case: the disk may not tell.
    let first = parts.first()?;
    let ours = ["codex-home", "home", "tmp", ".codex"];
    if parts.join("/") != written || ours.iter().any(|name| first.eq_ignore_ascii_case(name)) {
        return None;
    }
    Some(Marker {
        needs_head: written == ".git",
        path: PathBuf::from(written),
    })
}

/// The root markers of a `project_root_markers` value, when usher can carry every one.
/// The error is the first it cannot.
fn root_markers(item: &Item) -> Result<Vec<Marker>, String> {
    let other = || "a value that is not a list of names".to_string();
    item.as_array()
        .ok_or_else(other)?
        .iter()
        .map(|entry| {
            let written = entry.as_str().ok_or_else(other)?;
            marker(written).ok_or_else(|| format!("`{written}`"))
        })
        .collect()
}

/// Whether codex, mapping `directory`, would read the real codex home as a project layer.
/// It reads `.codex` in each directory from the given one up to the first that holds a
/// root marker, or in the given one alone when none does.
fn reaches_home(directory: &Path, written: &Path, markers: &[Marker], codex_home: &Path) -> bool {
    let resolved_home = fs::canonicalize(codex_home).ok();
    let is_home = |folder: PathBuf| {
        folder.is_dir() && (folder == codex_home || fs::canonicalize(&folder).ok() == resolved_home)
    };
    let marked = |folder: &Path| {
        markers.iter().any(|marker| {
            let path = folder.join(&marker.path);
            fs::metadata(&path).is_ok_and(|found| {
                !marker.needs_head || !found.is_dir() || path.join("HEAD").exists()
            })
        })
    };
    let walk = |from: &Path| {
        let found = from.ancestors().position(marked).unwrap_or(0);
        from.ancestors()
            .take(found + 1)
            .any(|folder| is_home(folder.join(".codex")))
    };
    // codex is given the resolved path. The path as written is walked as well, which is
    // stricter than codex on purpose: it can refuse where codex would not get there.
    walk(directory) || walk(written)
}

/// The allowlist. A key not named here is left out, so a key codex adds later is too.
fn keep(path: &[String], item: &Item) -> Keep {
    let parts: Vec<&str> = path.iter().map(String::as_str).collect();
    let table = item.as_table_like().is_some();
    let flag = item.as_bool().is_some();
    let number = item.as_integer().is_some();
    let text = item.as_str().is_some();
    let names = item
        .as_array()
        .is_some_and(|list| list.iter().all(|entry| entry.as_str().is_some()));
    let kept = |yes: bool| if yes { Keep::Value } else { Keep::Leave };
    let among = |set: &[&str]| kept(item.as_str().is_some_and(|value| set.contains(&value)));
    match parts.as_slice() {
        ["approval_policy"] if !table => among(&["untrusted", "on-failure", "on-request", "never"]),
        ["approvals_reviewer"] => among(&["user", "auto_review", "guardian_subagent"]),
        ["sandbox_mode"] => among(&["read-only", "workspace-write", "danger-full-access"]),
        ["web_search"] => among(&["disabled", "cached", "indexed", "live"]),
        ["model_reasoning_effort"] => among(&["none", "minimal", "low", "medium", "high", "xhigh"]),
        ["model_reasoning_summary"] => among(&["auto", "concise", "detailed", "none"]),
        ["model_verbosity"] => among(&["low", "medium", "high"]),
        ["forced_login_method"] => among(&["chatgpt", "api"]),
        ["cli_auth_credentials_store"] => among(&["file", "keyring", "auto", "ephemeral"]),
        ["file_opener"] => among(&["vscode", "vscode-insiders", "windsurf", "cursor", "none"]),
        ["personality"] => among(&["none", "friendly", "pragmatic"]),
        ["service_tier"] => among(&["fast", "flex", "priority", "ultrafast"]),
        ["projects", _, "trust_level"] => among(&["trusted", "untrusted"]),
        ["model_providers", _, "wire_api"] => among(&["responses"]),
        ["model" | "model_provider" | "review_model"] => kept(text),
        ["approval_policy"] if table => Keep::Descend,
        ["approval_policy", ..] if table => Keep::Descend,
        ["approval_policy", ..] => kept(flag),
        ["model_context_window" | "model_auto_compact_token_limit" | "project_doc_max_bytes"] => {
            kept(number)
        }
        [
            "hide_agent_reasoning"
            | "show_raw_agent_reasoning"
            | "disable_response_storage"
            | "allow_login_shell"
            | "suppress_unstable_features_warning"
            | "check_for_update_on_startup",
        ] => kept(flag),
        ["project_doc_fallback_filenames"] => kept(names),
        ["project_root_markers"] => kept(root_markers(item).is_ok()),
        ["projects" | "features" | "agents" | "mcp_servers" | "model_providers"] => Keep::Descend,
        ["projects", _] => Keep::Descend,
        ["features" | "agents", ..] if table => Keep::Descend,
        ["features", ..] => kept(flag),
        ["agents", ..] => kept(flag || number),
        ["mcp_servers" | "model_providers", _] => Keep::Descend,
        ["mcp_servers", _, "command"] => Keep::StandIn(STAND_IN_COMMAND),
        ["mcp_servers", _, "url"] => Keep::StandIn(STAND_IN_URL),
        ["mcp_servers", _, "enabled"] => kept(flag),
        ["mcp_servers", _, "startup_timeout_sec" | "tool_timeout_sec"] => kept(number),
        ["model_providers", _, "name"] => kept(text),
        ["model_providers", _, "requires_openai_auth"] => kept(flag),
        ["model_providers", _, "auth" | "aws" | "gateway_oauth"] => Keep::LeaveTable,
        _ if table => Keep::Descend,
        _ => Keep::Leave,
    }
}

/// A new item holding only the value, so no comment or formatting comes with it.
fn fresh(item: &Item) -> Option<Item> {
    if let Some(value) = item.as_bool() {
        Some(toml_edit::value(value))
    } else if let Some(value) = item.as_integer() {
        Some(toml_edit::value(value))
    } else if let Some(value) = item.as_str() {
        Some(toml_edit::value(value))
    } else {
        let entries: Option<toml_edit::Array> = item
            .as_array()?
            .iter()
            .map(|entry| entry.as_str())
            .collect();
        Some(toml_edit::value(entries?))
    }
}

fn rebuild(from: &dyn TableLike, path: &mut Vec<String>, left_out: &mut Vec<String>) -> Table {
    let mut to = Table::new();
    for (name, item) in from.iter() {
        path.push(name.to_string());
        match keep(path, item) {
            Keep::Value => match fresh(item) {
                Some(value) => {
                    to.insert(name, value);
                }
                None => left_out.push(print_path(path)),
            },
            Keep::StandIn(value) => {
                to.insert(name, toml_edit::value(value));
                left_out.push(print_path(path));
            }
            Keep::Leave | Keep::LeaveTable => left_out.push(print_path(path)),
            Keep::Descend => {
                if let Some(child) = item.as_table_like() {
                    let child = rebuild(child, path, left_out);
                    if !child.is_empty() {
                        to.insert(name, Item::Table(child));
                    }
                } else {
                    left_out.push(print_path(path));
                }
            }
        }
        path.pop();
    }
    to
}

/// Rebuilds a config file from the allowlisted keys, without its comments.
///
/// # Errors
///
/// A file that is not valid TOML is refused, without quoting it.
pub fn reduce_config(text: &str) -> Result<ReducedConfig, UsherError> {
    let source: DocumentMut = text.parse().map_err(|_| {
        failed(
            "the codex config file parses",
            "it does not parse as TOML",
            "run `codex --version` to see codex's own error, then fix the file",
        )
    })?;
    let mut left_out = Vec::new();
    let table = rebuild(source.as_table(), &mut Vec::new(), &mut left_out);
    let mut copy = DocumentMut::new();
    *copy.as_table_mut() = table;
    let markers = match source.get("project_root_markers") {
        Some(item) => root_markers(item),
        None => Ok(vec![Marker {
            path: PathBuf::from(".git"),
            needs_head: true,
        }]),
    };
    Ok(ReducedConfig {
        markers,
        text: copy.to_string(),
        left_out,
    })
}

/// The text of the real config file, empty when there is none. A link is followed only to
/// a regular file also named `config.toml`.
fn source_text(codex_home: &Path) -> Result<String, UsherError> {
    let refuse = |status: &str| {
        failed(
            "the codex config file can be read",
            status,
            "check the codex home",
        )
    };
    let unread = |why: io::Error| refuse(&format!("it cannot be read: {}", why.kind()));
    let mut path = codex_home.join("config.toml");
    match fs::symlink_metadata(&path) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(why) => return Err(unread(why)),
        Ok(found) if found.is_symlink() => {
            path = fs::canonicalize(&path).map_err(unread)?;
            if path.file_name().is_none_or(|name| name != "config.toml") {
                return Err(refuse("it is a link to a file with another name"));
            }
        }
        Ok(_) => {}
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(&path)
        .map_err(unread)?;
    if !file.metadata().map_err(unread)?.is_file() {
        return Err(refuse("it is not a regular file"));
    }
    let mut text = String::new();
    file.take(FILE_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(unread)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(refuse("it is larger than 1 MiB"));
    }
    Ok(text)
}

/// The private directory one read uses. Dropping it removes it.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn create(state_dir: &Path, config: &str, markers: &[Marker]) -> io::Result<Workspace> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(state_dir)?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let root = state_dir.join(format!("{PREFIX}{}-{stamp}-{n}", std::process::id()));
        let mut private = DirBuilder::new();
        private.mode(0o700);
        private.create(&root)?;
        let mut workspace = Workspace { root };
        // codex reports resolved paths, so the rewrite needs the resolved form.
        workspace.root = fs::canonicalize(&workspace.root)?;
        for name in ["codex-home", "home", "tmp"] {
            private.create(workspace.root.join(name))?;
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(workspace.root.join("codex-home/config.toml"))?
            .write_all(config.as_bytes())?;
        // codex walks up from its working directory, `home`, to the first directory with a
        // root marker. These end the walk here, inside usher's own directory.
        private.recursive(true);
        private.create(workspace.root.join(".git"))?;
        fs::write(workspace.root.join(".git/HEAD"), "ref: refs/heads/main\n")?;
        for marker in markers {
            let path = workspace.root.join(&marker.path);
            if !path.exists() {
                private.create(path).map_err(|why| {
                    io::Error::other(format!(
                        "the root marker `{}` cannot be made: {}",
                        marker.path.display(),
                        why.kind()
                    ))
                })?;
            }
        }
        Ok(workspace)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Only the directory this value made. A failure leaves it in the state directory.
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Maps one directory through codex's own app server, run against a reduced copy.
///
/// # Errors
///
/// A config file that cannot be read or parsed, a server that does not answer, or a
/// `config/read` that fails. No error carries codex's own message.
pub fn map_codex(
    knowledge: &KnowledgeFile,
    server: &dyn AppServer,
    read: &CodexRead<'_>,
) -> Result<SettingsMap, UsherError> {
    let reduced = reduce_config(&source_text(read.codex_home)?)?;
    if !read.directory.is_absolute() {
        return Err(failed(
            "the directory is an absolute path",
            "it is relative",
            "name the directory by its absolute path",
        ));
    }
    // One resolved path, for the check and for every request. One that cannot be sent as
    // text would be sent with replacement characters, and could name another directory.
    let resolved = fs::canonicalize(read.directory)
        .ok()
        .filter(|path| path.to_str().is_some());
    let Some(directory) = resolved else {
        return Ok(not_run(
            read.harness_version,
            "the directory cannot be resolved to a path codex can be given",
        ));
    };
    let markers = match &reduced.markers {
        Ok(markers) => markers,
        Err(marker) => {
            return Ok(not_run(
                read.harness_version,
                &format!("your project_root_markers holds {marker}, which usher cannot carry"),
            ));
        }
    };
    if reaches_home(&directory, read.directory, markers, read.codex_home) {
        return Ok(not_run(
            read.harness_version,
            "from this directory codex would read the real codex home as a project layer",
        ));
    }
    let workspace = Workspace::create(read.state_dir, &reduced.text, markers).map_err(|why| {
        failed(
            "the private copy can be made",
            &match why.kind() {
                io::ErrorKind::Other => why.to_string(),
                kind => kind.to_string(),
            },
            "check usher's state directory and your project_root_markers",
        )
    })?;
    let copy = workspace.root.join("codex-home");
    let dir = |path: &Path| path.display().to_string();
    let env = [
        ("CODEX_HOME", dir(&copy)),
        ("HOME", dir(&workspace.root.join("home"))),
        ("TMPDIR", dir(&workspace.root.join("tmp"))),
    ];
    let env: Vec<(&str, &str)> = env.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let requests = [
        (
            "config/read",
            json!({"cwd": dir(&directory), "includeLayers": true}),
        ),
        ("configRequirements/read", Value::Null),
        ("skills/list", json!({"cwds": [dir(&directory)]})),
    ];
    let answers = server.exchange(&env, &requests, DEADLINE).map_err(|why| {
        failed(
            "codex's app server answers",
            &why,
            "check `codex app-server`",
        )
    })?;
    let mut answers = answers.into_iter();
    let mut next = || {
        answers
            .next()
            .unwrap_or_else(|| Err("no answer".to_string()))
    };
    let result = next().map_err(|why| {
        failed(
            "config/read succeeds",
            &format!("config/read failed with {why}"),
            "run codex in the directory to see its own message",
        )
    })?;
    let requirements = next();
    let skills = next();

    let mut map = map_config_read_required(
        knowledge,
        read.harness_version,
        &result,
        requirements.as_ref().ok(),
    )?;
    match &requirements {
        Err(why) => map
            .not_observed
            .push(NotObserved::RequirementsNotRead(format!(
                "configRequirements/read failed with {why}"
            ))),
        Ok(reply) => match reply.get("requirements") {
            None => map.not_observed.push(NotObserved::RequirementsNotRead(
                "the reply has no requirements field".to_string(),
            )),
            Some(limits) => {
                let forced = limits
                    .get("featureRequirements")
                    .and_then(|features| features.get("plugins"));
                if forced.and_then(Value::as_bool) == Some(true) {
                    map.not_observed
                        .push(NotObserved::PluginsForcedByRequirement);
                }
            }
        },
    }
    let repo = read.repo.as_deref();
    map.trust = repo.and_then(|root| read_trust(knowledge, read.harness_version, &result, root));
    if let (Some(root), Some(trust)) = (repo, map.trust.as_mut())
        && record_left_out(root, &reduced.left_out)
    {
        trust.state = TrustState::NotChecked;
        trust.note = Some("usher did not give codex this record".to_string());
    }
    match skills {
        Ok(skills) => {
            // codex reports paths under the resolved directory it was asked about. The path
            // as given is matched too.
            let given = repo.unwrap_or(&directory);
            map.loaded_skills = project_skills(&skills, given);
            if let Ok(resolved) = fs::canonicalize(given)
                && resolved != given
            {
                map.loaded_skills.extend(project_skills(&skills, &resolved));
            }
            if reports_errors(&skills) {
                map.not_observed.push(NotObserved::SkillsNotRead(
                    "skills/list reported errors, so the list may be short".to_string(),
                ));
            }
        }
        Err(why) => map.not_observed.push(NotObserved::SkillsNotRead(format!(
            "skills/list failed with {why}"
        ))),
    }
    map.not_observed.push(NotObserved::CloudManagedConfig);
    if reduced.left_out.iter().any(|key| under(key, "skills")) {
        for skill in &mut map.loaded_skills {
            skill.enabled = None;
        }
    }
    withhold(&mut map, &reduced.left_out, &copy.join("config.toml"));
    drop_session_flags(&mut map);
    restore_paths(&mut map, &copy, read.codex_home);
    Ok(map)
}

/// The map of a directory codex is not started for.
fn not_run(harness_version: &str, why: &str) -> SettingsMap {
    SettingsMap {
        harness: HARNESS.to_string(),
        harness_version: Version::parse(harness_version)
            .ok()
            .map(|_| harness_version.to_string()),
        readings: Vec::new(),
        skipped_layers: Vec::new(),
        not_observed: vec![NotObserved::CodexNotRun(why.to_string())],
        trust: None,
        loaded_skills: Vec::new(),
    }
}

/// Whether any directory of a `skills/list` result carries an error entry. codex's own
/// message is not kept.
fn reports_errors(result: &Value) -> bool {
    result
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("errors").and_then(Value::as_array))
        .any(|errors| !errors.is_empty())
}

/// Marks every key the copy left out: no value, and said to be left out. A key codex did
/// not echo back still gets its row, except a trust record. A lower layer's value is not
/// called in effect, since the user's own value was not there to outrank it.
fn withhold(map: &mut SettingsMap, left_out: &[String], copy_file: &Path) {
    for key in left_out {
        if under(key, "projects") || under(key, "hooks.state") {
            continue;
        }
        let why = if key == "profile" { PROFILE } else { WITHHELD };
        let mut named = false;
        for reading in &mut map.readings {
            if !under(&reading.key, key) {
                continue;
            }
            if reading.layer == "user" {
                named = true;
                reading.status = ReadingStatus::ValueNotRead;
                reading.value = None;
                reading.note = Some(why.to_string());
            } else if BELOW_USER.contains(&reading.layer.as_str())
                && reading.status == ReadingStatus::InEffect
            {
                reading.status = ReadingStatus::NotDecided;
                reading.value = None;
                reading.note = Some(LOWER.to_string());
            }
        }
        if !named {
            map.readings.push(SettingReading {
                key: key.clone(),
                layer: "user".to_string(),
                source_path: copy_file.to_path_buf(),
                method: ReadingMethod::Rebuilt,
                status: ReadingStatus::ValueNotRead,
                entry_index: None,
                value: None,
                note: Some(why.to_string()),
            });
        }
    }
    map.readings.sort_by(|a, b| a.key.cmp(&b.key));
}

/// The only session flags are the ones usher passed, so their rows are not the person's
/// settings, and the key they set is not decided.
fn drop_session_flags(map: &mut SettingsMap) {
    map.readings
        .retain(|reading| reading.layer != "sessionFlags");
    map.skipped_layers
        .retain(|skipped| skipped.layer != "sessionFlags");
    for reading in &mut map.readings {
        if under(&reading.key, "features.plugins") {
            reading.status = ReadingStatus::NotDecided;
            reading.value = None;
            reading.note = Some(PLUGINS.to_string());
        }
    }
}

/// `text` with each mention of the copy's config file, as a word of its own, naming the
/// real one instead. codex's messages name that file; nothing else in free text is read
/// as a path.
fn renamed(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let before = text[..text.len() - rest.len() + at].chars().next_back();
        let mut after = rest[at + from.len()..].chars();
        let starts = before.is_none_or(char::is_whitespace);
        let ends = match after.next() {
            None => true,
            Some('.') => after.next().is_none_or(char::is_whitespace),
            Some(c) => c.is_whitespace(),
        };
        out.push_str(&rest[..at]);
        out.push_str(if starts && ends { to } else { from });
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}

/// A string that is as a whole a path inside the copy names the real home instead.
fn restore_value(value: &mut Value, copy: &Path, real: &Path) {
    match value {
        Value::String(text) => {
            if let Ok(rest) = Path::new(text.as_str()).strip_prefix(copy) {
                *text = real.join(rest).display().to_string();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| restore_value(v, copy, real)),
        Value::Object(map) => map.values_mut().for_each(|v| restore_value(v, copy, real)),
        _ => {}
    }
}

/// Puts the real codex home back where the reply names the copy.
fn restore_paths(map: &mut SettingsMap, copy: &Path, real: &Path) {
    let restore = |path: &mut PathBuf| {
        if let Ok(rest) = path.strip_prefix(copy) {
            *path = real.join(rest);
        }
    };
    let file = |home: &Path| home.join("config.toml").display().to_string();
    let (from, to) = (file(copy), file(real));
    for reading in &mut map.readings {
        restore(&mut reading.source_path);
        if let Some(value) = &mut reading.value {
            restore_value(value, copy, real);
        }
        if let Some(note) = &mut reading.note {
            *note = renamed(note, &from, &to);
        }
    }
    for skipped in &mut map.skipped_layers {
        skipped.reason = renamed(&skipped.reason, &from, &to);
    }
    if let Some(trust) = &mut map.trust {
        restore(&mut trust.source_path);
    }
    for skill in &mut map.loaded_skills {
        restore(&mut skill.path);
    }
}

/// The paths codex may have recorded `root` under: the resolved one first, then as given.
fn spellings(root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![root.to_path_buf()];
    if let Ok(resolved) = fs::canonicalize(root)
        && resolved != root
    {
        roots.insert(0, resolved);
    }
    roots
}

/// Whether the copy left out the trust record of `root` under either spelling, or a table
/// that holds it.
fn record_left_out(root: &Path, left_out: &[String]) -> bool {
    spellings(root).iter().any(|root| {
        let key = print_path(&[
            "projects".to_string(),
            root.display().to_string(),
            "trust_level".to_string(),
        ]);
        left_out.iter().any(|left| under(&key, left))
    })
}

/// The trust state of `root` by the trust key only, from the highest enabled layer that is
/// not a project layer and holds it: a repository cannot vouch for itself. `None` when
/// knowledge names no trust key for this version or the reply has no layers.
pub fn read_trust(
    knowledge: &KnowledgeFile,
    harness_version: &str,
    result: &Value,
    root: &Path,
) -> Option<TrustReading> {
    let version = Version::parse(harness_version).ok()?;
    let key = knowledge
        .items_for(HARNESS, &version)
        .find(|item| item.id() == "codex.trust-key")?
        .keys()
        .first()?;
    let layers = layers(result).ok()?;
    let roots = spellings(root);
    let found: Vec<(Option<&str>, PathBuf)> = roots
        .iter()
        .filter_map(|root| {
            let root = root.to_str()?;
            layers
                .iter()
                .filter(|l| l.known() && l.kind != "project" && l.disabled.is_none())
                .find_map(|layer| {
                    let level = layer.config?.get("projects")?.get(root)?.get(key)?;
                    Some((level.as_str(), layer.source.clone()))
                })
        })
        .collect();
    let mut note = None;
    let (mut state, source_path) = match found.first() {
        Some((level, source)) => {
            let state = match level {
                Some("trusted") => TrustState::Trusted,
                Some("untrusted") => TrustState::NotTrusted,
                _ => {
                    note = Some("the trust level is not one usher knows".to_string());
                    TrustState::NotChecked
                }
            };
            (state, source.clone())
        }
        None => {
            note = Some(
                "no record for this root; a parent folder's record is not looked for".to_string(),
            );
            let user = layers.iter().find(|layer| layer.kind == "user");
            (
                TrustState::NotRecorded,
                user.map(|layer| layer.source.clone()).unwrap_or_default(),
            )
        }
    };
    let folders: Vec<PathBuf> = roots
        .iter()
        .map(|root| root.join(".codex/config.toml"))
        .collect();
    let mut project = layers
        .iter()
        .filter(|layer| layer.kind == "project" && folders.contains(&layer.source));
    let disagrees = match state {
        TrustState::Trusted => project.any(|layer| layer.disabled.is_some()),
        TrustState::NotTrusted | TrustState::NotRecorded => {
            project.any(|layer| layer.disabled.is_none())
        }
        _ => false,
    };
    let unsure = if found.iter().any(|(level, _)| *level != found[0].0) {
        Some("the records for this directory's two paths disagree")
    } else if root.join(".git").is_file() {
        Some("a linked worktree; codex may read the main repository's record")
    } else if disagrees {
        Some("the record and the project layer codex loads disagree")
    } else {
        None
    };
    if let Some(why) = unsure {
        state = TrustState::NotChecked;
        note = Some(why.to_string());
    }
    Some(TrustReading {
        root: root.to_path_buf(),
        state,
        source_path,
        note,
    })
}

/// The skills of a `skills/list` result that sit in the repository, without their text.
pub fn project_skills(result: &Value, repo: &Path) -> Vec<LoadedSkill> {
    let folders = [repo.join(".agents/skills"), repo.join(".codex/skills")];
    let listed = |value: &Value, field: &str| value.get(field)?.as_array().cloned();
    listed(result, "data")
        .unwrap_or_default()
        .iter()
        .flat_map(|entry| listed(entry, "skills").unwrap_or_default())
        .filter_map(|skill| {
            let text = |field: &str| Some(skill.get(field)?.as_str()?.to_string());
            let path = PathBuf::from(text("path")?);
            folders
                .iter()
                .any(|folder| path.starts_with(folder))
                .then_some(())?;
            Some(LoadedSkill {
                name: text("name")?,
                path,
                scope: text("scope").unwrap_or_default(),
                enabled: skill.get("enabled").and_then(Value::as_bool),
            })
        })
        .collect()
}
