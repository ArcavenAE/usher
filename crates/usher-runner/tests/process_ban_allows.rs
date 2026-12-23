//! `usher-runner` is the only production spawner (AD-15, option A). The workspace clippy
//! configuration bans `std::process::Command` everywhere, and a test-only site that
//! spawns its own test binary carries a justified allow. This test keeps an allow from
//! appearing in production source outside this crate, so a later one shows up in review
//! as a failing test and not as a quiet attribute.
//!
//! Production source means a file under a crate's `src/`, without its `#[cfg(test)]`
//! items. `tests/` directories and `#[cfg(test)]` modules are not scanned,
//! because the ruling lets them carry an allow. The scan skips this crate, which holds
//! the one production allow.
//!
//! At the Red Gate the scan passes, since the ban is not in `clippy.toml` yet and no
//! allow exists in production source. It still guards: once the green commit adds the
//! ban and the allows, a stray allow in a production file makes it fail.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// Lints whose allow would lift the process ban. The ban is a `disallowed-types` entry in
/// `clippy.toml`, so an allow of either disallowed lint lifts it, and so does a blanket
/// allow.
const LIFTING: [&str; 5] = [
    "disallowed_types",
    "disallowed_methods",
    "clippy::all",
    "clippy::restriction",
    "warnings",
];

/// Production files, other than this crate's, that hold an allow of a disallowed lint for a
/// reason other than the process ban. `usher-egress` is the one crate that may open a
/// connection, and it allows those lints at its crate root for the http client.
const OTHER_BAN_EXCEPTIONS: [&str; 1] = ["usher-egress/src/lib.rs"];

/// Production files, other than this crate's, that start a process, each with the reason.
/// They are the named exceptions to "usher-runner is the only production spawner", and the
/// only production files that may carry an allow of the process ban. The PR body lists them.
const SPAWN_SITES: [(&str, &str); 3] = [
    (
        "usher-probes/src/run.rs",
        "runs a probe child in a scratch home; to move behind usher-runner later (tracked by an issue)",
    ),
    (
        "usher-testkit/src/scratch.rs",
        "test support: builds and runs the command a test starts under a scratch home",
    ),
    (
        "usher-testkit/src/harness.rs",
        "test support: asks a harness for its version in a scratch home",
    ),
];

/// The process-start forms a spawn site names.
const SPAWN_FORMS: [&str; 6] = [
    "Command::new",
    "process::Command",
    ".spawn(",
    ".output(",
    "process::{",
    ".exec(",
];

/// The only crate that may list `usher-testkit` under `[dependencies]`: its probes run
/// the testkit's scratch home as part of the product build (named exception).
const TESTKIT_RUNTIME_USER: &str = "usher-probes";

/// The index just past the brace that closes the block opened at `open`. Braces inside
/// string and character literals are skipped; raw strings are not recognised, so a raw
/// string holding an unbalanced brace ends the block early or runs it to the end of the
/// file, and the review sees the result either way.
fn block_end(text: &str, open: usize) -> usize {
    let chars: Vec<(usize, char)> = text[open..].char_indices().collect();
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        match chars[i].1 {
            '"' => {
                i += 1;
                while i < chars.len() && chars[i].1 != '"' {
                    i += if chars[i].1 == '\\' { 2 } else { 1 };
                }
            }
            '\'' => {
                // A character literal such as '{' or '\n'; a lifetime has no closing quote.
                if chars.get(i + 2).is_some_and(|c| c.1 == '\'') {
                    i += 2;
                } else if chars.get(i + 1).is_some_and(|c| c.1 == '\\') {
                    while i + 1 < chars.len() && chars[i + 1].1 != '\'' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return open + chars[i].0 + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    text.len()
}

/// The part of `text` that is production source: the text without its `#[cfg(test)]`
/// items, and without whole-line comments.
fn production_part(text: &str) -> String {
    let mut kept = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("#[cfg(test)]") {
        kept.push_str(&rest[..start]);
        let item = &rest[start..];
        // The item is a braced block (a module or function) or ends at a semicolon,
        // whichever comes first.
        let after = match (item.find('{'), item.find(';')) {
            (Some(open), Some(semi)) if semi < open => semi + 1,
            (Some(open), _) => block_end(item, open),
            (None, Some(semi)) => semi + 1,
            (None, None) => item.len(),
        };
        rest = &item[after..];
    }
    kept.push_str(rest);
    kept.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every attribute in `text` that allows (or expects) a lint that lifts the ban.
fn lifting_attributes(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = match (rest.find("#["), rest.find("#![")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    } {
        let from = &rest[start..];
        let Some(end) = from.find(']') else { break };
        let attribute = &from[..=end];
        let allows = attribute.contains("allow(") || attribute.contains("expect(");
        if allows && LIFTING.iter().any(|lint| attribute.contains(lint)) {
            found.push(attribute.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        rest = &from[end + 1..];
    }
    found
}

fn rust_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("a readable directory") {
            rust_files(&entry.expect("an entry").path(), out);
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        out.push(path.to_path_buf());
    }
}

/// The `src/` files of every crate except this one, as (path relative to `crates/`, text).
fn production_sources() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = Vec::new();
    for entry in fs::read_dir(&crates).expect("the crates directory") {
        let dir = entry.expect("an entry").path();
        let name = dir
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        if name == "usher-runner" || !dir.join("src").is_dir() {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&dir.join("src"), &mut files);
        for file in files {
            let relative = file
                .strip_prefix(&crates)
                .expect("under crates")
                .to_string_lossy()
                .into_owned();
            let text = fs::read_to_string(&file).expect("a readable file");
            sources.push((relative, text));
        }
    }
    sources
}

#[test]
fn no_production_source_outside_the_runner_allows_what_the_process_ban_forbids() {
    let sources = production_sources();
    let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
    for expected in [
        "usher-core/src/lib.rs",
        "usher-cli/src/lib.rs",
        "usher/src/main.rs",
        "usher-egress/src/lib.rs",
    ] {
        assert!(
            names.contains(&expected),
            "the scan must reach every crate, and missed {expected}: {names:?}"
        );
    }
    for (name, text) in &sources {
        if OTHER_BAN_EXCEPTIONS.contains(&name.as_str())
            || SPAWN_SITES.iter().any(|(site, _)| site == name)
        {
            continue;
        }
        let found = lifting_attributes(&production_part(text));
        assert!(
            found.is_empty(),
            "{name} allows a lint that lifts the process ban in production source: {found:?}. \
             Only usher-runner may spawn; a test-only site belongs in a tests/ directory or a \
             #[cfg(test)] module"
        );
    }
}

#[test]
fn the_one_listed_exception_still_holds_an_allow() {
    let sources = production_sources();
    for exception in OTHER_BAN_EXCEPTIONS {
        let (_, text) = sources
            .iter()
            .find(|(name, _)| name == exception)
            .unwrap_or_else(|| panic!("the exception {exception} is not a production file"));
        assert!(
            !lifting_attributes(&production_part(text)).is_empty(),
            "{exception} no longer allows anything, so it should leave the exception list"
        );
    }
}

#[test]
fn production_source_starts_a_process_only_at_the_named_spawn_sites() {
    for (name, text) in production_sources() {
        let production = production_part(&text);
        let forms: Vec<&str> = SPAWN_FORMS
            .iter()
            .copied()
            .filter(|form| production.contains(form))
            .collect();
        let listed = SPAWN_SITES.iter().any(|(site, _)| *site == name);
        assert!(
            listed || forms.is_empty(),
            "{name} starts a process in production source ({forms:?}) and is not a named \
             spawn site. Only usher-runner may spawn; add the site with its reason, or move it"
        );
    }
}

#[test]
fn every_named_spawn_site_still_starts_a_process() {
    let sources = production_sources();
    for (site, reason) in SPAWN_SITES {
        assert!(!reason.is_empty(), "{site} needs a reason");
        let (_, text) = sources
            .iter()
            .find(|(name, _)| name == site)
            .unwrap_or_else(|| panic!("the spawn site {site} is not a production file"));
        let production = production_part(text);
        assert!(
            SPAWN_FORMS.iter().any(|form| production.contains(form)),
            "{site} no longer starts a process, so it should leave the spawn-site list"
        );
    }
}

/// The crates whose `Cargo.toml` lists `usher-testkit` under `[dependencies]` or
/// `[build-dependencies]`, as opposed to `[dev-dependencies]`.
fn runtime_testkit_users() -> Vec<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut users = Vec::new();
    for entry in fs::read_dir(&crates).expect("the crates directory") {
        let dir = entry.expect("an entry").path();
        let name = dir
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        let Ok(manifest) = fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        if name != "usher-testkit" && lists_testkit_outside_dev(&manifest) {
            users.push(name);
        }
    }
    users.sort();
    users
}

fn lists_testkit_outside_dev(manifest: &str) -> bool {
    let mut section = "";
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
        } else if line.starts_with("usher-testkit")
            && (section == "[dependencies]" || section == "[build-dependencies]")
        {
            return true;
        }
    }
    false
}

#[test]
fn usher_testkit_is_a_dev_dependency_everywhere_but_the_named_crate() {
    assert_eq!(
        runtime_testkit_users(),
        [TESTKIT_RUNTIME_USER],
        "usher-testkit is test support: it spawns under a scratch home, so a crate other \
         than {TESTKIT_RUNTIME_USER} must list it under [dev-dependencies] only"
    );
}

#[test]
fn the_testkit_scan_tells_a_dev_dependency_from_a_runtime_one() {
    assert!(lists_testkit_outside_dev(
        "[dependencies]\nusher-testkit.workspace = true\n"
    ));
    assert!(lists_testkit_outside_dev(
        "[build-dependencies]\nusher-testkit = { path = \"x\" }\n"
    ));
    assert!(!lists_testkit_outside_dev(
        "[dependencies]\nusher-core.workspace = true\n[dev-dependencies]\nusher-testkit.workspace = true\n"
    ));
}

// ---- the scan itself ----

#[test]
fn the_scan_finds_each_attribute_form_that_lifts_the_ban() {
    for attribute in [
        "#[allow(clippy::disallowed_types)]",
        "#![allow(clippy::disallowed_methods)]",
        "#[allow(dead_code, clippy::disallowed_types)]",
        "#[expect(clippy::disallowed_types, reason = \"spawns\")]",
        "#![allow(clippy::all)]",
        "#[allow(clippy::restriction)]",
        "#![allow(warnings)]",
        "#[cfg_attr(not(test), allow(clippy::disallowed_types))]",
        "#[allow(\n    clippy::disallowed_types,\n)]",
    ] {
        let text = format!("{attribute}\nfn f() {{}}\n");
        assert_eq!(
            lifting_attributes(&production_part(&text)).len(),
            1,
            "{attribute}"
        );
    }
}

#[test]
fn the_scan_lets_other_attributes_and_test_code_through() {
    for text in [
        "#[allow(dead_code)]\nfn f() {}",
        "#![deny(warnings)]\nfn f() {}",
        "#[derive(Debug)]\nstruct S;",
        "// #[allow(clippy::disallowed_types)]\nfn f() {}",
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    #![allow(clippy::disallowed_types)]\n}",
        "#[cfg(test)]\nuse std::process::Command;\nfn f() {}",
    ] {
        assert!(
            lifting_attributes(&production_part(text)).is_empty(),
            "{text}"
        );
    }
}

#[test]
fn the_scan_finds_an_allow_that_follows_a_test_module() {
    let text = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = \"{\"; }\n}\n#[allow(clippy::disallowed_types)]\nfn g() {}\n";
    assert_eq!(lifting_attributes(&production_part(text)).len(), 1);
    let two = "#[cfg(test)]\nmod a {}\n#[cfg(test)]\nmod b {}\n#![allow(warnings)]\n";
    assert_eq!(lifting_attributes(&production_part(two)).len(), 1);
}
