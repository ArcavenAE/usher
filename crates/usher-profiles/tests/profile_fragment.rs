//! I-673 U2: a profile fragment for a harness that names the keys a profile may own is
//! refused when it sets any other key (docs/design/settings-renderer.md, D2). The caller
//! passes the keys, read from harness knowledge; this crate does not know the harness.
//! Fixtures are generated in a scratch directory per test and removed afterwards.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use usher_core::UsherError;
use usher_profiles::{FragmentFormat, HarnessRule, LoadRules, Profile, Source};

const MANIFEST: &str = r#"name = "team-setup"
version = "2026.11"

[harnesses.claude-code]
versions = ">=2.1.317, <3.0.0"
"#;

/// The keys knowledge marks profile-ownable for Claude Code (U1).
const OWNED: [&str; 7] = [
    "permissions.allow",
    "permissions.ask",
    "permissions.deny",
    "autoMode.environment",
    "autoMode.allow",
    "autoMode.soft_deny",
    "autoMode.hard_deny",
];

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "usher-frag-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("create scratch");
        Scratch(dir)
    }

    fn profile(&self, fragment: &str) -> PathBuf {
        let dir = self.0.join("p");
        fs::create_dir_all(dir.join("claude-code")).expect("create profile dir");
        fs::write(dir.join("profile.toml"), MANIFEST).expect("write manifest");
        fs::write(dir.join("claude-code/settings.json"), fragment).expect("write fragment");
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rules(owned: bool) -> LoadRules {
    let rule = HarnessRule::new("claude-code", "settings.json", FragmentFormat::Json);
    LoadRules::new(vec![if owned {
        rule.with_owned_keys(&OWNED)
    } else {
        rule
    }])
}

fn load(fragment: &str, owned: bool) -> Result<Vec<Profile>, UsherError> {
    let scratch = Scratch::new();
    let dir: &Path = &scratch.profile(fragment);
    Profile::load(&Source::Directory(dir.to_path_buf()), &rules(owned))
}

fn shown(err: &UsherError) -> String {
    format!(
        "{} | {} | {} | {}",
        err.step(),
        err.check(),
        err.status(),
        err.next_action()
    )
}

/// Every row of D2's table, with the fragment that sets it, and the path the refusal names.
const BARRED: [(&str, &str); 9] = [
    (
        r#"{"env": {"ANTHROPIC_API_KEY": "canary"}}"#,
        "env.ANTHROPIC_API_KEY",
    ),
    (
        r#"{"env": {"CLAUDE_CODE_AUTO_MODE_SERVER": "1"}}"#,
        "env.CLAUDE_CODE_AUTO_MODE_SERVER",
    ),
    (r#"{"apiKeyHelper": "get-key.sh"}"#, "apiKeyHelper"),
    (r#"{"model": "sonnet"}"#, "model"),
    (r#"{"advisorModel": "opus"}"#, "advisorModel"),
    (
        r#"{"permissions": {"defaultMode": "auto"}}"#,
        "permissions.defaultMode",
    ),
    (
        r#"{"permissions": {"blockReadsOutsideWorkingDirectories": true}}"#,
        "permissions.blockReadsOutsideWorkingDirectories",
    ),
    (r#"{"hooks": {"PreToolUse": []}}"#, "hooks.PreToolUse"),
    (
        r#"{"statusLine": {"type": "command", "command": "x"}}"#,
        "statusLine.type",
    ),
];

#[test]
fn fragment_with_only_list_entries_loads() {
    let fragment = r#"{"permissions": {"allow": ["Bash(ls)"], "deny": []}, "autoMode": {"allow": ["$defaults", "x"]}}"#;
    let profiles = load(fragment, true).unwrap_or_else(|e| panic!("refused: {}", shown(&e)));
    let leaves = profiles[0]
        .fragment("claude-code")
        .expect("the fragment")
        .leaves()
        .to_vec();
    assert!(
        leaves.contains(&"permissions.allow".to_string()),
        "{leaves:?}"
    );
    assert!(leaves.contains(&"autoMode.allow".to_string()), "{leaves:?}");
}

#[test]
fn fragment_refuses_every_barred_path() {
    // Positive control, in the same run: the same loader with the keys named loads a
    // list-only fragment, so a loader that refuses everything cannot pass.
    load(r#"{"permissions": {"allow": ["Bash(ls)"]}}"#, true)
        .unwrap_or_else(|e| panic!("the control was refused: {}", shown(&e)));
    for (fragment, path) in BARRED {
        let text = match load(fragment, true) {
            Ok(_) => panic!("`{path}` must be refused, and it loaded"),
            Err(err) => shown(&err),
        };
        assert!(
            text.contains(path),
            "the refusal does not name `{path}`: {text}"
        );
        assert!(
            text.contains("may own")
                && text.contains("permissions.allow")
                && text.contains("autoMode.hard_deny"),
            "the refusal does not list what a profile may own: {text}"
        );
        assert!(
            !text.contains("canary"),
            "a value reached the refusal: {text}"
        );
    }
}

#[test]
fn a_key_nobody_listed_is_refused_too() {
    match load(r#"{"somethingNew": ["x"]}"#, true) {
        Ok(_) => panic!("an unlisted key must be refused, and it loaded"),
        Err(err) => assert!(shown(&err).contains("somethingNew"), "{}", shown(&err)),
    }
}

/// Control, not a red for new code: a harness rule that names no owned keys keeps loading
/// every fragment, so existing callers do not change.
#[test]
fn a_rule_without_owned_keys_loads_any_fragment_control() {
    load(r#"{"model": "sonnet", "env": {"A": "b"}}"#, false)
        .unwrap_or_else(|e| panic!("refused: {}", shown(&e)));
}

/// Exact leaf match: a key that only starts with an owned key, and an object under an owned
/// key, are not the owned key.
#[test]
fn a_key_that_merely_starts_with_an_owned_key_is_refused() {
    load(r#"{"permissions": {"allow": ["x"]}}"#, true)
        .unwrap_or_else(|e| panic!("the control was refused: {}", shown(&e)));
    for (fragment, path) in [
        (
            r#"{"permissions": {"allowAll": ["x"]}}"#,
            "permissions.allowAll",
        ),
        (
            r#"{"permissions": {"allow": {"x": 1}}}"#,
            "permissions.allow.x",
        ),
    ] {
        match load(fragment, true) {
            Ok(_) => panic!("`{path}` must be refused, and it loaded"),
            Err(err) => assert!(shown(&err).contains(path), "{}", shown(&err)),
        }
    }
}

/// A profile never prints a fixture value through `Debug`, so a log or an error that
/// formats one cannot carry a value read from a fragment (D1: never extracted).
#[test]
fn debug_of_a_loaded_profile_holds_no_fragment_value() {
    let profiles = load(r#"{"permissions": {"allow": "canary-entry"}}"#, true)
        .unwrap_or_else(|e| panic!("the control was refused: {}", shown(&e)));
    let text = format!("{profiles:?}");
    assert!(
        text.contains("permissions.allow"),
        "the leaf path is printed: {text}"
    );
    assert!(
        !text.contains("canary-entry"),
        "a fragment value is printed in Debug"
    );
    let fragment = profiles[0].fragment("claude-code").expect("the fragment");
    let text = format!("{fragment:?}");
    assert!(
        !text.contains("canary-entry"),
        "a fragment value is printed in Debug"
    );
    // A rule with no owned keys loads any fragment, so an env value can sit in a Profile.
    let profiles = load(r#"{"env": {"ANTHROPIC_API_KEY": "canary-env"}}"#, false)
        .unwrap_or_else(|e| panic!("the control was refused: {}", shown(&e)));
    let fragment = profiles[0].fragment("claude-code").expect("the fragment");
    assert!(
        !format!("{profiles:?}").contains("canary-env"),
        "an env value is printed in a Profile's Debug"
    );
    assert!(
        !format!("{fragment:?}").contains("canary-env"),
        "an env value is printed in a Fragment's Debug"
    );
}

/// An empty object has no leaf, so it is checked on its own: it loads only strictly above an
/// owned path, compared segment by segment. Each row names the path the refusal gives.
#[test]
fn an_empty_object_outside_the_owned_paths_is_refused() {
    for fragment in ["{}", r#"{"permissions": {}}"#, r#"{"autoMode": {}}"#] {
        load(fragment, true).unwrap_or_else(|e| panic!("`{fragment}` was refused: {}", shown(&e)));
    }
    for (fragment, path) in [
        (r#"{"hooks": {}}"#, "hooks"),
        (r#"{"env": {"X": {}}}"#, "env.X"),
        (r#"{"perm": {}}"#, "perm"),
        (r#"{"auto": {}}"#, "auto"),
        (r#"{"permissionsX": {}}"#, "permissionsX"),
        (r#"{"permissions": {"allow": {}}}"#, "permissions.allow"),
        (
            r#"{"permissions": {"allow": {"x": {}}}}"#,
            "permissions.allow.x",
        ),
        (
            r#"{"permissions": {"allowAll": {}}}"#,
            "permissions.allowAll",
        ),
        (r#"{"permissions.allow": {}}"#, r#""permissions.allow""#),
    ] {
        match load(fragment, true) {
            Ok(_) => panic!("`{fragment}` must be refused, and it loaded"),
            Err(err) => assert!(
                shown(&err).contains(&format!("`{path}` is not a key")),
                "{}",
                shown(&err)
            ),
        }
    }
    load(r#"{"hooks": {}}"#, false)
        .unwrap_or_else(|e| panic!("without owned keys nothing changes: {}", shown(&e)));
}

/// An owned path written as one key is another path, and is refused.
#[test]
fn an_owned_path_written_as_one_key_is_refused() {
    match load(r#"{"permissions.allow": ["x"]}"#, true) {
        Ok(_) => panic!("a dotted key must be refused, and it loaded"),
        Err(err) => assert!(
            shown(&err).contains(r#"`"permissions.allow"` is not a key"#),
            "{}",
            shown(&err)
        ),
    }
}

/// An empty fragment server has no leaf, and it would replace the shared server of its name
/// with an entry that has no fields. Without owned keys a fragment entry still replaces the
/// shared one.
#[test]
fn an_empty_fragment_server_does_not_replace_the_shared_one() {
    const SHARED: &str = "\n[mcp_servers.shared]\ncommand = \"shared-cmd\"\n";
    let rule = || {
        HarnessRule::new("claude-code", "settings.json", FragmentFormat::Json)
            .with_mcp_path("mcpServers")
    };
    let load_shared = |fragment: &str, rule: HarnessRule| {
        let scratch = Scratch::new();
        let dir = scratch.profile(fragment);
        fs::write(dir.join("profile.toml"), format!("{MANIFEST}{SHARED}")).expect("write manifest");
        Profile::load(&Source::Directory(dir), &LoadRules::new(vec![rule]))
    };
    let owned = || rule().with_owned_keys(&OWNED);

    let profiles = load_shared("{}", owned())
        .unwrap_or_else(|e| panic!("the control was refused: {}", shown(&e)));
    let entry = profiles[0]
        .mcp_entry("claude-code", "shared")
        .expect("the shared entry");
    assert_eq!(entry.field_str("command"), Some("shared-cmd"));

    for (fragment, path) in [
        (r#"{"mcpServers": {"shared": {}}}"#, "mcpServers.shared"),
        (
            r#"{"mcpServers": {"shared": {"env": {}}}}"#,
            "mcpServers.shared.env",
        ),
        (r#"{"mcpServers": {}}"#, "mcpServers"),
    ] {
        match load_shared(fragment, owned()) {
            Ok(_) => panic!("`{fragment}` must be refused, and it loaded"),
            Err(err) => assert!(
                shown(&err).contains(&format!("`{path}` is not a key")),
                "{}",
                shown(&err)
            ),
        }
        load_shared(fragment, rule())
            .unwrap_or_else(|e| panic!("without owned keys nothing changes: {}", shown(&e)));
    }
}

/// An empty list permits no leaf, and the refusal says that instead of an empty list.
#[test]
fn an_empty_list_of_owned_keys_permits_no_leaf() {
    let rule =
        HarnessRule::new("claude-code", "settings.json", FragmentFormat::Json).with_owned_keys(&[]);
    let scratch = Scratch::new();
    let dir = scratch.profile(r#"{"permissions": {"allow": []}}"#);
    let err = match Profile::load(&Source::Directory(dir), &LoadRules::new(vec![rule])) {
        Ok(_) => panic!("an empty list must permit no leaf"),
        Err(err) => err,
    };
    assert!(
        shown(&err).contains("a profile may own no key for `claude-code`"),
        "the refusal does not say that no key may be owned: {}",
        shown(&err)
    );
}

/// TOML and YAML empty tables are checked as JSON ones are.
#[test]
fn an_empty_toml_table_or_yaml_mapping_is_refused_too() {
    for (format, loads, refused) in [
        (FragmentFormat::Toml, "[permissions]\n", "[hooks]\n"),
        (FragmentFormat::Yaml, "permissions: {}\n", "hooks: {}\n"),
    ] {
        let rule = || {
            LoadRules::new(vec![
                HarnessRule::new("claude-code", "settings.json", format).with_owned_keys(&OWNED),
            ])
        };
        let scratch = Scratch::new();
        let source = Source::Directory(scratch.profile(loads));
        Profile::load(&source, &rule())
            .unwrap_or_else(|e| panic!("`{loads}` was refused: {}", shown(&e)));
        scratch.profile(refused);
        match Profile::load(&source, &rule()) {
            Ok(_) => panic!("`{refused}` must be refused, and it loaded"),
            Err(err) => assert!(
                shown(&err).contains("`hooks` is not a key"),
                "{}",
                shown(&err)
            ),
        }
    }
}
