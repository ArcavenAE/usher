//! Story 1.10, part B: the reduced copy of the codex home and the app-server read.
//!
//! codex's app server writes into its home, so it runs against a new private directory
//! that holds a rebuilt `config.toml` and nothing else. The rebuild is an allowlist: a
//! value is copied only where its key cannot carry a credential. Everything else is left
//! out and named. The server gets `PATH` and three directories of usher's own.

use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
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
/// What every copy directory's name starts with, and the age at which one left by a killed
/// run is removed.
const PREFIX: &str = "codex-read-";
const STALE: Duration = Duration::from_secs(3600);
const WITHHELD: &str = "not given to codex by usher; value not read";
/// A stand-in that lets codex accept a server entry whose transport was left out.
const STAND_IN_COMMAND: &str = "usher-withheld";
const STAND_IN_URL: &str = "https://withheld.invalid/";

/// A config file with every value that can carry a secret replaced.
#[derive(Debug)]
pub struct ReducedConfig {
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
    match parts.as_slice() {
        [
            "model"
            | "model_provider"
            | "model_reasoning_effort"
            | "model_reasoning_summary"
            | "model_verbosity"
            | "approvals_reviewer"
            | "sandbox_mode"
            | "web_search"
            | "profile"
            | "personality"
            | "service_tier"
            | "review_model"
            | "file_opener"
            | "forced_login_method"
            | "cli_auth_credentials_store",
        ] => kept(text),
        ["approval_policy"] if table => Keep::Descend,
        ["approval_policy"] => kept(text),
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
        ["project_doc_fallback_filenames" | "project_root_markers"] => kept(names),
        ["projects" | "features" | "agents" | "mcp_servers" | "model_providers"] => Keep::Descend,
        ["projects", _] => Keep::Descend,
        ["projects", _, "trust_level"] => kept(text),
        ["features" | "agents", ..] if table => Keep::Descend,
        ["features", ..] => kept(flag),
        ["agents", ..] => kept(flag || number),
        ["mcp_servers" | "model_providers", _] => Keep::Descend,
        ["mcp_servers", _, "command"] => Keep::StandIn(STAND_IN_COMMAND),
        ["mcp_servers", _, "url"] => Keep::StandIn(STAND_IN_URL),
        ["mcp_servers", _, "enabled"] => kept(flag),
        ["mcp_servers", _, "startup_timeout_sec" | "tool_timeout_sec"] => kept(number),
        ["model_providers", _, "name" | "wire_api"] => kept(text),
        ["model_providers", _, "requires_openai_auth"] => kept(flag),
        ["model_providers", _, "auth" | "aws" | "gateway_oauth"] => Keep::LeaveTable,
        _ if table => Keep::Descend,
        _ => Keep::Leave,
    }
}

fn rebuild(from: &dyn TableLike, path: &mut Vec<String>, left_out: &mut Vec<String>) -> Table {
    let mut to = Table::new();
    for (name, item) in from.iter() {
        path.push(name.to_string());
        match keep(path, item) {
            Keep::Value => {
                to.insert(name, item.clone());
            }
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

/// Rebuilds a config file from the values that cannot carry a secret.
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
    Ok(ReducedConfig {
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
    fn create(state_dir: &Path, config: &str) -> io::Result<Workspace> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(state_dir)?;
        remove_stale(state_dir);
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
        Ok(workspace)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Only the directory this value made. A failure leaves it for the next run.
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Removes copies a killed run left behind: directories with usher's own prefix, an hour old.
fn remove_stale(state_dir: &Path) {
    let Ok(entries) = fs::read_dir(state_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
        let old = entry
            .metadata()
            .ok()
            .filter(fs::Metadata::is_dir)
            .and_then(|found| found.modified().ok()?.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if ours && old {
            let _ = fs::remove_dir_all(entry.path());
        }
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
    let workspace = Workspace::create(read.state_dir, &reduced.text).map_err(|why| {
        failed(
            "the private copy can be made",
            &why.kind().to_string(),
            "check usher's state directory",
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
            json!({"cwd": dir(read.directory), "includeLayers": true}),
        ),
        ("configRequirements/read", Value::Null),
        ("skills/list", json!({"cwds": [dir(read.directory)]})),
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
    let requirements = next().ok();
    let skills = next();

    let mut map = map_config_read_required(
        knowledge,
        read.harness_version,
        &result,
        requirements.as_ref(),
    )?;
    let repo = read.repo.as_deref();
    map.trust = repo.and_then(|root| read_trust(knowledge, read.harness_version, &result, root));
    match skills {
        Ok(skills) => {
            map.loaded_skills = project_skills(&skills, repo.unwrap_or(read.directory));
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
    withhold(&mut map, &reduced.left_out, &copy.join("config.toml"));
    restore_paths(&mut map, &copy, read.codex_home);
    Ok(map)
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
/// not echo back still gets its row.
fn withhold(map: &mut SettingsMap, left_out: &[String], copy_file: &Path) {
    for key in left_out {
        let mut named = false;
        for reading in &mut map.readings {
            if reading.layer == "user" && under(&reading.key, key) {
                named = true;
                reading.status = ReadingStatus::ValueNotRead;
                reading.value = None;
                reading.note = Some(WITHHELD.to_string());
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
                note: Some(WITHHELD.to_string()),
            });
        }
    }
    map.readings.sort_by(|a, b| a.key.cmp(&b.key));
}

/// Puts the real codex home back where the reply names the copy.
fn restore_paths(map: &mut SettingsMap, copy: &Path, real: &Path) {
    let restore = |path: &mut PathBuf| {
        if let Ok(rest) = path.strip_prefix(copy) {
            *path = real.join(rest);
        }
    };
    let (from, to) = (copy.display().to_string(), real.display().to_string());
    for reading in &mut map.readings {
        restore(&mut reading.source_path);
        if let Some(Value::String(text)) = &mut reading.value
            && text.starts_with(&from)
        {
            *text = text.replacen(&from, &to, 1);
        }
    }
    if let Some(trust) = &mut map.trust {
        restore(&mut trust.source_path);
    }
    for skill in &mut map.loaded_skills {
        restore(&mut skill.path);
    }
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
    let root_text = root.to_str()?;
    let found = layers
        .iter()
        .filter(|layer| layer.kind != "project" && layer.disabled.is_none())
        .find_map(|layer| {
            let level = layer.config?.get("projects")?.get(root_text)?.get(key)?;
            Some((level.as_str(), layer.source.clone()))
        });
    let mut note = None;
    let (mut state, source_path) = match found {
        Some((Some("trusted"), source)) => (TrustState::Trusted, source),
        Some((Some("untrusted"), source)) => (TrustState::NotTrusted, source),
        Some((_, source)) => {
            note = Some("the trust level is not one usher knows".to_string());
            (TrustState::NotChecked, source)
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
    let mut project = layers.iter().filter(|layer| layer.kind == "project");
    let disagrees = match state {
        TrustState::Trusted => project.any(|layer| layer.disabled.is_some()),
        TrustState::NotTrusted => project.any(|layer| layer.disabled.is_none()),
        _ => false,
    };
    if disagrees {
        state = TrustState::NotChecked;
        note = Some("the record and the project layer codex loads disagree".to_string());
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
                enabled: skill.get("enabled").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}
