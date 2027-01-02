# Deferred work

- source_spec: `_bmad-output/implementation-artifacts/spec-1-2-scratch-homes-and-the-observation-invariant.md`
  summary: `Probe::Missing` covers both an absent binary and one that fails `--version`; a broken pinned binary skips instead of failing.
  evidence: the matrix row requires Missing for a failing `--version`; a distinct variant is a spec change.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-2-scratch-homes-and-the-observation-invariant.md`
  summary: `--version` runs with no timeout, and `command()` inherits XDG_* and credential variables.
  evidence: `harness::probe` calls `.output()`; `ScratchHome::command` sets five variables only. Unverified severity: medium. Settled by the first adapter story that runs a real harness.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-2-scratch-homes-and-the-observation-invariant.md`
  summary: the watched set may miss goose data and state directories, and there is no exclusion list for volatile paths. `~/.claude.json` and the Claude Code managed settings directories are watched since Story 1.5 PR C.
  evidence: unverified against the research map; matters when stories 1.6 and later guard live real homes.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-4-signed-harness-knowledge-updates-without-a-client-release.md`
  summary: the highest accepted knowledge sequence is not persisted, so a restart resets rollback protection to the embedded sequence.
  evidence: `Knowledge::update` compares against the in-memory file; the store that can hold the floor arrives with Story 1.5.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-4-signed-harness-knowledge-updates-without-a-client-release.md`
  summary: nothing outside `usher-knowledge` calls `Knowledge::update` or reports the updated knowledge version.
  evidence: `SupportReport` and the usher binary still read the embedded file; the caller is a later story.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-4-signed-harness-knowledge-updates-without-a-client-release.md`
  summary: the CI step that keeps ed25519-dalek and blake2 out of `usher` will need a scoped exception when host keys (AD-13) put ed25519-dalek in a shipping crate.
  evidence: the spine Stack table lists ed25519-dalek for host keys; maybe-false until that story exists.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: a later prune of inventory rows needs a migration that relaxes the ABORT triggers on `inventory_run` and `inventory_source`.
  evidence: PR B makes both tables insert-only by trigger (architect ruling 01M7GFSGTF); no story prunes them yet, and the disk budget (AD-7) is the first reason one would.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: closed in PR C. The store open refuses a state directory owned by another uid, and the state directory comes from the account database, not `$HOME`.
  evidence: `nix` (feature `user`) in `usher-store` gives the uid and the account home; the resolver tests cover both.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: closed. The frozen Never line allows creating the missing standard parents of the state directory at 0700; the operator ruled it on 2026-11-15 (relayed by director 01M7GG8BXE) and PR B creates them.
  evidence: the Renegotiated note in the spec's frozen block; the store tests for missing and existing parents.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the seat part `toolchain` has no seed item. The files that declare a toolchain (`mise.toml`, `rust-toolchain.toml`, `.tool-versions`) belong to other tools, not to Claude Code, and reading their contents is outside the settings-file rule. A later story can seed a presence-only item once each file is cited to its own tool's documentation.
  evidence: no Claude Code page names these files; the mise and rustup documentation are the owning references.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the seat parts `packs` and `fleet-client` have no seed item, because no path is cited yet. Ask the sideshow repository for its install directory, the beads repository for its client environment file, and the marvel and director repositories for their client config, each cited to that repository's own document at a commit.
  evidence: the schema 4 `seat` class supports a `listing` read for a directory and a `presence` read for a file; only the citations are missing.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: MCP registrations in `~/.claude.json` (user and local scope) are not seeded. The vendor page says user-scoped servers "are stored in `~/.claude.json`" without a key path, and local-scope servers sit under that project's path, keyed by the project directory. A seat key path has one `*` level and cannot name the launch directory, so `projects.*` would read the servers of every project.
  evidence: the vendor's MCP page; a later change can add a launch-directory key path to the `names` read, or settle the user-scope key path with a probe.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the key name `oauthAccount` rests on an observation on one host on 2026-11-20 (membership only), not on a vendor page, which says only that `~/.claude.json` holds account details. The seed item cites that page and says so in its summary.
  evidence: a later probe can settle the name, after which the item's reference kind becomes `probe`.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: which directory Claude Code loads `.mcp.json` from in a subdirectory launch is not stated. The vendor pages say only "project root" and "at the root". The seat inventory lists both the launch directory and the repository root, and says which of the two is loaded is not stated.
  evidence: the MCP and directory pages; a probe with a positive control can settle it.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the local settings file has exceptions that knowledge cannot state yet: outside git, a repository root that is the home directory, Windows, and a root the user does not own, where the file stays beside `.claude/settings.json`. In a worktree the file is at the main checkout's root, not at the repository root of the worktree. Both belong with the launch-directory work.
  evidence: the settings page says "If you start Claude Code in a subdirectory of a git repository, it reads and writes that file at the repository root", and that Claude Code "reads the shared `.claude/settings.json` from the session's primary working directory, so to use a file committed at the repository root, start Claude Code there."
- source_spec: `_bmad-output/implementation-artifacts/spec-1-2-scratch-homes-and-the-observation-invariant.md`
  summary: knowledge does not refuse two managed sources of one harness with the same rank over overlapping versions and platforms; the adapter reads two present ones as unknown.
  evidence: PR C reads a tie as "two managed sources share rank <n>" and never guesses; a structural check in `usher-knowledge` would catch it before a file is signed.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the adapter names the item `claude-code.managed-control-keys` by id to find the keys that carry no policy; a knowledge field on the item would say so without the id.
  evidence: schema 3 has class `keys` and nothing marks which list is the control list; the full Claude Code key list is a later knowledge change.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: key names are listed sorted by name, not in file order, and values are parsed in memory and dropped.
  evidence: the workspace has no streaming JSON reader; reading file order or skipping a nested value without parsing it needs `serde` or the `raw_value` feature of serde_json.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the host id is the output of `hostname`, run once per inventory.
  evidence: std has no hostname call and the dependency list for PR C is `nix` for the account-home resolver only; a later change can read it from the account database tooling.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: knowledge accepts `${CONFIG_DIR}` in a `version_from` launcher or layout; the binder rule checks source paths only. A knowledge refusal at parse time is the next step.
  evidence: nothing in the seeded knowledge does it. The version is read before it is known, so a `${CONFIG_DIR}` in a launcher resolves under the config directory as known before the version, which can give a guessed Known.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: with `CLAUDE_CONFIG_DIR` set, Claude Code keeps its global state file under that directory, not at `${HOME}/.claude.json`. The seed names `${HOME}/.claude.json`, so on such a host the inventory reads a file the harness does not use there, which may be stale or absent. Hosts that do not set the variable are unaffected. The window runs from this change's merge to the follow-up that moves the path; nothing is released in it.
  evidence: the vendor's directory page says "If you set CLAUDE_CONFIG_DIR, every ~/.claude path on this page lives under that directory instead. The same applies to .claude.json, which otherwise sits at ~/.claude.json". The follow-up adds a global-state path token bound by `CLAUDE_CONFIG_DIR` with a default of `${HOME}`, and moves the global-state source to it.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: changing the status or method list of `map_setting` needs a version 4 table rebuild, because SQLite cannot alter a stored CHECK. The same applies to any other check on that table. The rebuild step must copy the rows, keep the insert-only triggers, and run in the same one-transaction migration as the earlier steps.
  evidence: the table is created at version 3 with its checks written from `STATUSES` and `METHODS`; `the_stored_method_and_status_checks_are_these_exact_lists` fails on a changed list. The change that rebuilds the table adds a red test that opens a version 3 file holding rows and expects them kept, the new check in force and the triggers present.
- source_spec: `_bmad-output/implementation-artifacts/spec-1-5-claude-code-settings-inventory.md`
  summary: the child-process test removes `CLAUDE_CONFIG_DIR` from the child's environment by name. A later variable that binds a launch path would be inherited from the host and could change what the test reads.
  evidence: when a binder variable is added, the test removes every launch variable the knowledge names, read from the knowledge file and not listed by hand.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: `permissions.defaultMode` is seeded with its own merge rule, so the map shows every layer's value and says what applies is not decided. A narrower form would stay plain scalar unless a project or local layer sets `auto` or `bypassPermissions`, and only then read "not decided (<value> in <layer> does not take effect there; what applies instead is not stated)", which gives the common case its value back. Done in Story 1.7: knowledge names the ignored values, the key merges as a scalar, and only the values ranked below an ignored one read not decided.
  evidence: the settings reference says `auto` and `bypassPermissions` "don't take effect from project or local settings" and does not say what applies instead; the narrower form needs a ruling of its own, or a probe that states the fallback.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the settings reference says that for conversations the VS Code extension starts, Claude Code reads only user, managed and `--settings` values. That launch context is not mapped yet, so the map's layers for it are not stated.
  evidence: the settings reference entry for `permissions.defaultMode`; story 1.9 maps the launch directories and is where the extension's launch context belongs.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the profile walk lists every name in a directory and sorts them before it checks the 64-file cap, and it does not count directories, so a directory that holds a very large number of names, or a very wide tree, costs time and memory before any cap applies. For a directory a person names on their own disk that costs only time.
  evidence: before a git source lands, the walk counts every entry it lists, directories and files, and stops reading a directory once the count passes the cap. The number is set with the provisional file and profile limits when that source is built.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the map reader names two not-observed items from names written in the reader: the organization default model, keyed to the listed key `model`, and the built-in classifier rules, keyed to the `autoMode.` key prefix. A knowledge field on the settings key would move both names out of code.
  evidence: the reader reads no such field today, and the knowledge schema has none; a knowledge field, which would be a schema change, would let the two checks move to it, and the red that pins each item stays as it is.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the harness can raise a settings error for a whole file when one value fails its schema; the reader does not run the schema, so the other keys in that file keep their rows and the file reads as readable.
  evidence: the vendor's settings page says a value the schema rejects can raise a settings error for the file; a later story that models it needs a probe that shows which values are rejected, and a status for a file the harness refuses.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the map verb parses the reader's printed key path back into segments to store the JSON array of segments. A `segments` field on the reading in the port would drop the round trip.
  evidence: the printed path quotes every segment that holds a dot, a quote or whitespace, so the split is unambiguous and two reds pin it; a field on the port types is a change to the reader's interface, which the reader's review round had already closed.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: in the map reader, a sensitive list entry returns before the broken-layer note is added, so a sensitive list key under an unreadable layer carries no "more entries may apply". No seeded list key is sensitive today, so no reading is affected yet.
  evidence: the review of the reader PR read the sensitive-entry branch of the list merge, which pushes its row before the note is joined; a later seed that marks a list key sensitive needs the note added there, with its own red.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: two unreadable files in one layer, such as the repository root's local file and the launch directory's local file, would each add a clause, so the note would name that layer twice.
  evidence: the note builds one clause per unreadable source, and sources of one layer are not merged first; the not-read items name each file by path, so the note could name each layer once.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the first change that copies a real codex home with the copy in `usher-probes` must create the copy root with mode 0700 and delete it on drop, and pin both with tests, because the copy holds whatever tokens `config.toml` carries for its lifetime.
  evidence: the probe crate's copy function makes a directory under the scratch root with the default mode; probes never copy a real home, so nothing exercises it yet. The first caller is the codex map story.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the same change must close the gap between checking a file and opening it. It should take the entry's metadata without following a link and require a regular file, open it, take the open file's metadata and require the same device and inode, then copy from the open file. A swap between the check and the open then fails. This needs only the standard library.
  evidence: `CodexCopy::create` checks the entry type and then copies by path, so a file replaced by a link between the two would be followed. No probe copies a real home, so the window is not reachable from probes.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: the launcher's one timeout covers both a sandboxed start that has not yet reached the harness and a harness that runs too long, so both read "not run: timed out after <n> s". Telling them apart needs to see the moment the harness is exec'd, through kqueue NOTE_EXEC or proc_pidpath: either the event feature on the existing `nix` pin, or a one-module exception to `forbid(unsafe_code)`. Neither is needed today; a later story takes it up if a report needs the two told apart.
  evidence: `Launcher::run` sets the deadline after `spawn` returns, and the stall seen on a heavily loaded host is `sandbox-exec` and `sh` doing their own work before the harness starts, so the timeout test files carry a note that such a host can fail them as a timeout.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: Story 1.7 does not report an entry `claude doctor` rejects as declared and not in effect. usher never runs the harness or its doctor, so it would need a validity rule per key in harness knowledge.
  evidence: left out of Story 1.7 on 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: Story 1.7 does not report OTEL settings in a project or local file as declared and not in effect. Harness knowledge has no OTEL item, and the ruled list of settings keys is unchanged.
  evidence: left out of Story 1.7 on 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. usher shows whether the repository root is trusted but not what an untrusted folder leaves unapplied. The narrow case is to report the project file's `permissions.allow` rows as declared and not in effect when the root does not read trusted. The page says trusting a parent folder does not count for allow rules or additional directories, so a parent's record does not cover them. It also says trust accepted in the home directory is held for the session only and not written, so a missing record there does not show that trust was never accepted. Done on 2027-01-02: harness knowledge names the layers of `permissions.allow` that wait for trust, and the map reports them from the trust record. `additionalDirectories` is still not a listed key.
  evidence: <https://code.claude.com/docs/en/permissions>, "Project allow rules and workspace trust" and "What runs before you trust a folder", read 2027-01-02. `allow` and `additionalDirectories` in the committed project file wait for trust, `deny` and `ask` still apply; whole project layers are not skipped.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: a value Claude Code does not know, or of the wrong type, in a higher file reads in effect and shadows a good value below, for `permissions.defaultMode` as for other scalar keys. Harness knowledge states no valid values per key. Done on 2027-01-02 for the keys with a closed list (`permissions.defaultMode`, `managedSourcesBehavior`).
  evidence: the Claude Code map matches only the values knowledge says a layer ignores, and ranks every other value as it stands.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: `auto` or `bypassPermissions` in the user file reads in effect also when the key that disables that mode is set (`disableAutoMode`, also accepted as `permissions.disableAutoMode`, or `permissions.disableBypassPermissionsMode`). The map does not read those keys.
  evidence: <https://code.claude.com/docs/en/settings-reference#disableautomode> and <https://code.claude.com/docs/en/settings-reference#permissions-disablebypasspermissionsmode>, read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: a settings file in a folder usher may not enter is listed under `not_checked`, which the map does not read, so the layer below reads in effect.
  evidence: the Claude Code source listing names such a file in `not_checked` and leaves it out of `sources`; the map reads only `sources`.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. A value of the wrong type for a key with no list of valid values is not detected, so the other keys of that file read as decided although Claude Code may skip the whole file.
  evidence: <https://code.claude.com/docs/en/settings#fix-a-broken-settings-file>, read 2027-01-02. The example of a `-p` run drops the whole file for a number given as a string.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. Outside a repository Claude Code keys folder trust on the directory it was started from, and that trust covers the subdirectories apart from a nested repository. usher does not read that record, so the project and local `permissions.allow` rows there read not decided also where Claude Code applies them.
  evidence: <https://code.claude.com/docs/en/permissions#project-allow-rules-and-workspace-trust>, read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. In the configuration home (the home directory, or a directory whose `.claude` is set as `CLAUDE_CONFIG_DIR`, except where that directory is inside a git repository and the local settings are kept at the repository root) the local file's allow rules need no trust. usher does not recognise that place, so without a trusted record, or at the home directory, those rows read not decided although Claude Code applies them.
  evidence: <https://code.claude.com/docs/en/permissions#when-your-local-settings-file-needs-trust>, read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. With several managed sources, usher picks the one that counts by its key names, so a source whose policy keys are all `null` still wins over the one below it.
  evidence: <https://code.claude.com/docs/en/managed-settings#when-an-admin-document-counts-as-present> ("It sets any policy key to a value other than `null`"), read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. An entry of the wrong type inside a permission list, such as `null`, reads in effect.
  evidence: <https://code.claude.com/docs/en/managed-settings#find-entries-claude-code-dropped> ("first skips each individual entry it can repair, such as one invalid permission rule"), read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. Claude Code keys the trust of a git worktree on the main checkout's root. usher does not look up the main checkout's trust, so allow rules in a worktree read not decided also where Claude Code applies them.
  evidence: <https://code.claude.com/docs/en/permissions#project-allow-rules-and-workspace-trust> ("In a worktree, it uses the main checkout's root"), read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. While a managed `deny` or `ask` list cannot be read at all, Claude Code withholds `allow` and `additionalDirectories`. usher still reads those `allow` entries in effect.
  evidence: <https://code.claude.com/docs/en/managed-settings#keys-that-fail-closed>, read 2027-01-02.
- source_spec: `_bmad-output/planning-artifacts/epics.md`
  summary: deferred on 2027-01-02. Most `env` values wait for folder trust too. usher does not apply that to `env.CLAUDE_CODE_AUTO_MODE_SERVER`.
  evidence: <https://code.claude.com/docs/en/settings#a-value-you-set-is-ignored> and the settings page's "The key waits for trust", read 2027-01-02.
