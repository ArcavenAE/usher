---
title: 'Every launch directory, with consent for discovery (Story 1.9)'
type: 'feature'
created: '2026-12-22'
status: 'draft'
route: 'dispatch'
baseline_commit: '80fc728c354221bbbf781495076130e73cbc1c33'
review_loop_iteration: 0
context: ['{project-root}/_bmad-output/implementation-artifacts/epic-1-context.md']
---

<frozen-after-approval reason="human-owned intent: do not modify unless human renegotiates">

## Intent

**Problem:** usher sees one directory at a time: the one a verb is run in or given. A person who launches a harness from many places, or from a launchd job, has no map of those launches and no way to say which directories usher may look at (FR-5).

**Approach:** Let a person name roots and directories, search named roots once to a fixed depth, keep what is found and what harness records name as proposals, map only what the person confirms, and key a scheduled launch as its own environment (AD-10, AD-17). How consent, records, search limits and launchd jobs are represented is open (Q-a to Q-h below) and is not decided by this spec.

## Boundaries & Constraints

**Always:** `#![forbid(unsafe_code)]`; a find or a harness record is a proposal and nothing is mapped until the person confirms it (AD-10); named roots and the consent are recorded; `environment_key` in `usher-core` is the one function that keys an environment (AD-17); paths and file names usher looks for come from harness knowledge, never adapter code (AD-6); environment variables of a launch are recorded by name, and a value only where harness knowledge marks the variable a setting, never a credential; stored state is insert-only and holds no file contents; every failure is a `UsherError`; the Story 1.2 observation invariant passes for every run.

**Never:** search `~` unless the person names it; map a proposal; read a value from a harness record (discovery takes directory names only); write any harness file or trust record; run a harness, `launchctl` or any other command to find launches; record a variable value knowledge does not mark readable; read instruction, skill or agent files beyond testing whether the four markers exist (Story 1.8).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Waits on |
|----------|--------------|---------------------------|----------|
| Fresh store | no directory confirmed | only harness-knowledge locations are read; record finds are proposals, none mapped | Q-a, Q-b, Q-g |
| Named root | a person names a root | one depth-limited search for `.git`, `.claude/`, `.codex/`, `AGENTS.md`; finds are proposals; root and consent are recorded | Q-c, Q-d, Q-e |
| Home not named | any search | nothing above or beside a named root is read | none |
| Home named | the person names `~` | searched, under the limits Q-c sets | Q-c |
| Include or exclude | a person excludes a directory or root | it is neither proposed nor mapped; the choice is recorded | Q-d, Q-e |
| Missing or unreadable directory | a root or find that cannot be read | reported with a reason, never silently dropped | none |
| Scheduled launch | a launchd job that starts a harness | its own environment, variables by name | Q-f |

</frozen-after-approval>

## Open questions (rulings pending)

A proposal is the builder's, recorded as context, and is not an answer. Red Gate does not start on a part until the questions it depends on are ruled.

**Q-a. May usher read the Claude Code `projects` key names?** `epic-1-context.md:29` and the AD-8 heading say trust records are never read or written. The AD-8 body (`ARCHITECTURE-SPINE.md:156-157`) says they "are read for discovery (AD-10) and never written", and the Story 1.9 criteria name `projects` keys. This is narrower than Story 1.7 Q-d: names only, no trust value.
- Proposal (builder): allow the key names, and correct the two texts to "never written".

**Q-b. Which harness records does 1.9 read?** AD-10 names Claude Code, codex and the desktop app. The codex and desktop-app adapters are Stories 1.10 and 1.12, and each file belongs to exactly one adapter (AD-6).
- Proposal (builder): Claude Code only; each later adapter story adds its own records.

**Q-c. What bounds the search?** "Depth-limited" has no number. Also open: whether links are followed, and what happens under macOS folders that prompt the person for access.
- Proposal (builder): depth 4 below the named root; follow no symlinks; stop descending at a find; skip Desktop, Documents, Downloads, Music, Pictures, Movies and Library unless the named root is one of them or inside one, and report each skip.

**Q-d. Where are roots, consent and include or exclude kept?** AD-10 says they are journaled, and the journal is Story 6.1.
- Proposal (builder): insert-only tables in `usher-store`, raising `user_version` from 3; Story 6.1 takes them into the journal. Story 1.7 Q-a option 2 would raise the same number, so whichever lands second takes the next one.

**Q-e. Which verbs?** `inventory`, `map <dir>` and `tools` exist.
- Proposal (builder): `usher look <root>...`, `usher proposals`, `usher include <dir>`, `usher exclude <dir>`.

**Q-f. How is a launchd job found and keyed?** AD-17 keys an environment by host, user, harness, directory and the launch variables knowledge names. A job that sets none of them, in a directory also used from a shell, gets the same key as the shell, while Story 1.9 says the job is its own launch context. Also open: which job directories are read, and how binary property lists are parsed.
- Option 1: add the job label to the key. This changes the key's text form, which the store keys on.
- Option 2: keep the key and record the job as an attribute of the environment. The job is then not a separate environment.
- Proposal (builder): option 1, adding a segment only for a scheduled launch so stored keys do not change; user-level `LaunchAgents` only, location from harness knowledge. A parser dependency needs its own yes.

**Q-g. Does running `usher map <dir>` or `usher inventory` confirm that directory?**
- Proposal (builder): yes, for that directory only, and it is recorded as confirmed by that verb.

**Q-h. The split.**
- Proposal (builder): A for named roots, search, consent and include or exclude; B for harness-record proposals; C for scheduled launches.

Held out (builder proposal): the VS Code extension launch context in `deferred-work.md`, which no criterion here names.

## Parts (provisional until Q-h is ruled)

| Part | Content | Waits on | Based on |
|---|---|---|---|
| A | named roots, the search, consent, include and exclude | Q-c, Q-d, Q-e, Q-g | main |
| B | proposals from harness records | Q-a, Q-b | A |
| C | scheduled launches | Q-f | A |

## Code Map

- `crates/usher-core/src/environment.rs` -- the key; changes only if Q-f option 1 is ruled
- `crates/usher-core/` -- the proposal, root and consent types and their port
- `crates/usher-knowledge/` -- the record location and key for B; the job location for C
- `crates/usher-adapter-claude-code/` -- B: directory names from the global state file
- `crates/usher-store/` -- the new insert-only tables and their migration
- `crates/usher-cli/` -- the verbs
- `_bmad-output/implementation-artifacts/sprint-status.yaml` -- 1-9 moves as the supervisor specifies

## Tasks & Acceptance

**Execution:**
- [ ] reds first for each part, run by a second seat and shown failing on assertions before any implementation
- [ ] A, B and C as ruled

**Acceptance Criteria:**
- Given a fresh install, when usher observes before any directory is confirmed, then it reads only harness-knowledge locations, and directories found in harness records are kept as proposals, none mapped
- Given named roots, when usher is asked to look, then it runs one depth-limited search for `.git`, `.claude/`, `.codex/` and `AGENTS.md`, proposes what it finds, records the roots and the consent, and never searches `~` unless it is named
- Given any directory or root, the person can include or exclude it
- Given a launchd job that starts a harness, when it is mapped, then it is its own launch context keyed by host, user, harness, directory and launch context, with its variables recorded by name and a value only for a variable knowledge marks a setting

## Verification

**Commands:**
- `cargo fmt --all -- --check` -- expected: no diff
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` -- expected: no warnings
- `cargo test --locked --workspace --all-targets` -- expected: all pass
- `cargo deny check` (CI only) -- expected: green
