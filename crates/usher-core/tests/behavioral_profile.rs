//! Story 1.15, part D: the behavioral profile is generated from the egress
//! registry, published as a versioned file, and kept in step with the code.
//!
//! The checked-in file is `docs/behavioral-profile.md`. It has two sections:
//! usher's own calls, then delegated runs listed by installer.

use std::{fs, path::PathBuf};

use usher_core::{
    ALL, DELEGATED_INSTALLERS, DELEGATED_NOTE, Method, PROFILE_VERSION, Place, descriptor,
    render_behavioral_profile,
};

const CALLS_HEADING: &str = "## Usher's own calls";
const DELEGATED_HEADING: &str = "## Delegated runs";

fn published_file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/behavioral-profile.md")
}

fn method_word(method: Method) -> &'static str {
    match method {
        Method::Get => "GET",
        Method::Post => "POST",
    }
}

fn place_word(place: Place) -> &'static str {
    match place {
        Place::Path => "path",
        Place::Header => "header",
        Place::Query => "query",
        Place::Body => "body",
    }
}

/// The text of one section: from its heading to the next `## ` heading or the end.
fn section<'a>(profile: &'a str, heading: &str) -> &'a str {
    let start = profile
        .find(heading)
        .unwrap_or_else(|| panic!("the profile has no `{heading}` section:\n{profile}"));
    let rest = &profile[start + heading.len()..];
    match rest.find("\n## ") {
        Some(end) => &rest[..end],
        None => rest,
    }
}

#[test]
fn the_profile_is_not_empty_and_says_its_version() {
    let profile = render_behavioral_profile();
    assert!(!profile.is_empty(), "the generator produced no profile");
    assert!(
        profile.contains(&format!("profile-version: {PROFILE_VERSION}")),
        "the profile must carry a `profile-version: {PROFILE_VERSION}` line:\n{profile}"
    );
    assert_eq!(
        PROFILE_VERSION, 1,
        "the first published layout is version 1"
    );
}

#[test]
fn the_profile_has_the_two_sections_in_order() {
    let profile = render_behavioral_profile();
    let calls = profile
        .find(CALLS_HEADING)
        .unwrap_or_else(|| panic!("no `{CALLS_HEADING}` section:\n{profile}"));
    let delegated = profile
        .find(DELEGATED_HEADING)
        .unwrap_or_else(|| panic!("no `{DELEGATED_HEADING}` section:\n{profile}"));
    assert!(
        calls < delegated,
        "usher's own calls come before delegated runs"
    );
    assert_eq!(
        profile.matches("\n## ").count() + usize::from(profile.starts_with("## ")),
        2
    );
}

#[test]
fn every_registered_call_is_listed_with_endpoint_purpose_and_fields() {
    let profile = render_behavioral_profile();
    let calls = section(&profile, CALLS_HEADING);
    assert!(
        !ALL.is_empty(),
        "the registry lists at least the knowledge fetch"
    );
    for egress in ALL {
        let d = descriptor(*egress);
        assert!(
            calls.contains(&format!("### {}", d.name)),
            "call `{}` has no `### {}` entry in the calls section:\n{calls}",
            d.name,
            d.name
        );
        assert!(
            calls.contains(&format!(
                "- endpoint: {} https://{}{}",
                method_word(d.method),
                d.host,
                d.path
            )),
            "call `{}` does not show `- endpoint: {} https://{}{}`:\n{calls}",
            d.name,
            method_word(d.method),
            d.host,
            d.path
        );
        assert!(
            calls.contains(d.purpose),
            "call `{}` does not show its purpose:\n{calls}",
            d.name
        );
        assert!(
            calls.contains(&format!("- answer limit: {} bytes", d.max_body_bytes)),
            "call `{}` does not show its answer limit {}:\n{calls}",
            d.name,
            d.max_body_bytes
        );
        for field in d.fields {
            let line = format!(
                "{} ({}): {}",
                field.name,
                place_word(field.place),
                field.meaning
            );
            assert!(
                calls.contains(&line),
                "call `{}` does not list the field line `{line}`:\n{calls}",
                d.name
            );
        }
    }
}

#[test]
fn every_delegated_installer_is_listed_with_the_fixed_note() {
    let profile = render_behavioral_profile();
    let delegated = section(&profile, DELEGATED_HEADING);
    assert!(!DELEGATED_INSTALLERS.is_empty());
    for installer in DELEGATED_INSTALLERS {
        assert_eq!(
            installer.note, DELEGATED_NOTE,
            "installer `{}` must carry the fixed note, so the profile cannot say more or less",
            installer.name
        );
        let line = format!("- {}: {}", installer.name, DELEGATED_NOTE);
        assert!(
            delegated.contains(&line),
            "installer `{}` is not listed as `{line}`:\n{delegated}",
            installer.name
        );
    }
    assert!(
        delegated.contains(DELEGATED_NOTE),
        "the delegated section must carry the fixed note `{DELEGATED_NOTE}`"
    );
}

#[test]
fn the_delegated_section_names_no_usher_endpoint() {
    let profile = render_behavioral_profile();
    let delegated = section(&profile, DELEGATED_HEADING);
    assert!(
        !delegated.contains("https://"),
        "delegated runs are the installer's own traffic and list no endpoint:\n{delegated}"
    );
    let calls = section(&profile, CALLS_HEADING);
    for installer in DELEGATED_INSTALLERS {
        assert!(
            !calls.contains(&format!("- {}:", installer.name)),
            "installer `{}` belongs in the delegated section, not in usher's own calls",
            installer.name
        );
    }
}

#[test]
fn the_profile_is_the_same_every_time_and_plain_ascii() {
    let first = render_behavioral_profile();
    assert!(!first.is_empty(), "the generator produced no profile");
    assert_eq!(
        first,
        render_behavioral_profile(),
        "generation must be deterministic"
    );
    assert!(first.is_ascii(), "the profile is plain ASCII text");
    assert!(first.ends_with('\n'), "the profile ends with one newline");
    assert!(
        !first.ends_with("\n\n"),
        "the profile ends with one newline, not two"
    );
}

#[test]
fn the_published_file_is_exactly_what_the_registry_generates() {
    let path = published_file();
    let on_disk = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the published profile {} is missing or unreadable ({e}); generate it with `cargo run -p usher-core --example behavioral_profile > docs/behavioral-profile.md`",
            path.display()
        )
    });
    assert_eq!(
        on_disk,
        render_behavioral_profile(),
        "docs/behavioral-profile.md is out of step with the egress registry; regenerate it with `cargo run -p usher-core --example behavioral_profile > docs/behavioral-profile.md`"
    );
}
