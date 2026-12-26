//! Story 1.13, carry: each stale-key probe records its harness version and
//! result in the knowledge item it verifies (epics.md, Story 1.13; FR-35). The
//! embedded file holds one hazards item per probe: its reference is the probe
//! itself, its versions cover the version the probe ran against, and its
//! summary states the result. A harness may hold several, one per probe. Public API only.

use std::path::Path;

use usher_knowledge::{Class, KnowledgeFile, ReferenceKind, Version};

/// One probe entry: the harness, the versions the entry applies to, versions it
/// must not apply to, the probe file, and exact phrases the summary must carry.
struct Entry {
    harness: &'static str,
    applies: &'static [&'static str],
    not_applies: &'static [&'static str],
    probe_file: &'static str,
    phrases: &'static [&'static str],
}

const ENTRIES: [Entry; 3] = [
    Entry {
        harness: "codex",
        // First release 0.149.0 (rust-v0.149.0 notes list #39630); probed on 0.160.1.
        applies: &["0.149.0", "0.160.1"],
        not_applies: &["0.148.0", "0.100.0"],
        probe_file: "codex_approval_policy.rs",
        phrases: &[
            "approval_policy = \"untrusted\" fails",
            "PR 39630",
            "2026-08-20",
            "first release 0.149.0",
            "release notes rust-v0.149.0",
            "https://github.com/openai/codex/releases/tag/rust-v0.149.0",
            "https://github.com/openai/codex/releases/tag/rust-v0.148.0",
            "Verified by probe on 0.160.1",
        ],
    },
    Entry {
        harness: "claude-code",
        applies: &["2.1.341"],
        not_applies: &["99.0.0", "1.0.0"],
        probe_file: "claude_unknown_key.rs",
        phrases: &[
            "skip silently",
            "unknown top-level settings key",
            "Verified by probe on 2.1.341",
        ],
    },
    Entry {
        harness: "goose",
        applies: &["1.59.1"],
        not_applies: &["99.0.0", "0.1.0"],
        probe_file: "goose_unknown_key.rs",
        phrases: &[
            "skip silently",
            "unknown config key",
            "Verified by probe on 1.59.1",
        ],
    },
];

fn version(text: &str) -> Version {
    Version::parse(text).expect("a version")
}

/// The locator an entry's item must carry.
fn locator(entry: &Entry) -> String {
    format!("crates/usher-probes/src/probes/{}", entry.probe_file)
}

/// The items for one probe entry at `installed`: the harness's items whose
/// reference is that probe.
fn probe_items<'a>(
    file: &'a KnowledgeFile,
    entry: &'a Entry,
    installed: &'a Version,
) -> Vec<&'a usher_knowledge::Item> {
    let wanted = locator(entry);
    file.items_for(entry.harness, installed)
        .filter(|item| {
            item.reference().kind() == ReferenceKind::Probe && item.reference().locator() == wanted
        })
        .collect()
}

#[test]
fn every_probe_item_is_listed_and_no_probe_has_two() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    let mut unmatched: Vec<&usher_knowledge::Item> = file
        .items()
        .iter()
        .filter(|item| item.reference().kind() == ReferenceKind::Probe)
        .collect();
    for entry in &ENTRIES {
        let wanted = locator(entry);
        let (found, rest): (Vec<_>, Vec<_>) = unmatched.into_iter().partition(|item| {
            item.harness() == entry.harness && item.reference().locator() == wanted
        });
        assert_eq!(
            found.len(),
            1,
            "{} {}: want one item for this probe, found {:?}",
            entry.harness,
            entry.probe_file,
            found.iter().map(|item| item.id()).collect::<Vec<_>>()
        );
        unmatched = rest;
    }
    assert!(
        unmatched.is_empty(),
        "probe items no entry lists: {:?}",
        unmatched.iter().map(|item| item.id()).collect::<Vec<_>>()
    );
}

#[test]
fn each_stale_key_probe_has_one_hazards_item_for_the_version_it_ran_against() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    for entry in &ENTRIES {
        for text in entry.applies {
            let installed = version(text);
            let items = probe_items(&file, entry, &installed);
            assert_eq!(
                items.len(),
                1,
                "{} {text}: want one probe item, found {:?}",
                entry.harness,
                items.iter().map(|item| item.id()).collect::<Vec<_>>()
            );
            assert_eq!(items[0].class(), Class::Hazards, "{}", items[0].id());
        }
        let ids: Vec<String> = entry
            .applies
            .iter()
            .map(|text| {
                probe_items(&file, entry, &version(text))[0]
                    .id()
                    .to_string()
            })
            .collect();
        assert!(
            ids.windows(2).all(|pair| pair[0] == pair[1]),
            "{}: the in-range versions resolve to different items: {ids:?}",
            entry.harness
        );
    }
}

#[test]
fn the_reference_names_a_probe_file_that_exists() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for entry in &ENTRIES {
        for text in entry.applies {
            let installed = version(text);
            let items = probe_items(&file, entry, &installed);
            let item = items.first().unwrap_or_else(|| {
                panic!(
                    "{} {text}: no probe item to read a locator from",
                    entry.harness
                )
            });
            let locator = item.reference().locator();
            assert!(root.join(locator).is_file(), "{locator} is not a file");
        }
    }
}

#[test]
fn the_summary_states_the_result_the_probe_verified() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    for entry in &ENTRIES {
        for text in entry.applies {
            let installed = version(text);
            let items = probe_items(&file, entry, &installed);
            let item = items.first().unwrap_or_else(|| {
                panic!(
                    "{} {text}: no probe item to read a summary from",
                    entry.harness
                )
            });
            for phrase in entry.phrases {
                assert!(
                    item.summary().contains(phrase),
                    "{} {text}: the summary lacks `{phrase}`: {}",
                    item.id(),
                    item.summary()
                );
            }
        }
    }
}

#[test]
fn the_item_is_dated_on_or_after_the_probe_run() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    for entry in &ENTRIES {
        for text in entry.applies {
            let installed = version(text);
            let items = probe_items(&file, entry, &installed);
            let item = items.first().unwrap_or_else(|| {
                panic!(
                    "{} {text}: no probe item to read a date from",
                    entry.harness
                )
            });
            let verified = item.last_verified().to_string();
            assert!(
                verified.as_str() >= "2026-12-10",
                "{} {text}: last verified {verified} is before the probes ran",
                item.id()
            );
        }
    }
}

#[test]
fn the_entry_applies_to_its_range_and_to_no_version_outside_it() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    for entry in &ENTRIES {
        for text in entry.applies {
            assert_eq!(
                probe_items(&file, entry, &version(text)).len(),
                1,
                "{} {text}: control, a version in range has its entry",
                entry.harness
            );
        }
        for text in entry.not_applies {
            assert!(
                probe_items(&file, entry, &version(text)).is_empty(),
                "{} {text}: a probe entry applies to a version outside its range",
                entry.harness
            );
        }
    }
}

#[test]
fn a_content_change_raises_the_seed_sequence() {
    let file = KnowledgeFile::embedded().expect("the embedded file passes the check");
    assert_eq!(file.version().schema_version(), 6);
    assert!(
        file.version().sequence() >= 6,
        "the new items raise the sequence from 5, found {}",
        file.version().sequence()
    );
}
