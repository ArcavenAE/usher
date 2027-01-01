#!/usr/bin/env bash
# Tests that the release build is gated on the repo variable USHER_TRUSTED_KEYS.
# While the variable is empty, build-release must be skipped and the job
# release-keys-notice must run and print a ::notice, so main CI ends green with
# a visible reason. Once the variable is set, the reverse holds. It reads the
# real .github/workflows/ci.yml with yq and evaluates each job's `if` for a push
# to main, with vars.USHER_TRUSTED_KEYS set to the value under test.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
ci="$root/.github/workflows/ci.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }
[[ -s "$ci" ]] || { echo "workflow not found: $ci" >&2; exit 2; }

# runs <job> <value of USHER_TRUSTED_KEYS> [event] [ref]: prints 1 if the job's
# `if` holds for the event and ref (default: a push to main), 0 if not, "missing" if the job does not exist, and "refused"
# for an expression this evaluator does not read.
runs() {
  local cond
  cond="$(yq -r ".jobs.\"$1\".if // \"__none__\"" "$ci" | tr '\n' ' ')"
  [[ "$(yq -r ".jobs | has(\"$1\")" "$ci")" == true ]] || { echo missing; return 0; }
  python3 -I -c '
import re, sys
e, keys, event, ref = sys.argv[1:5]
if e.strip() == "__none__":
    print(1); sys.exit(0)
e = e.replace("vars.USHER_TRUSTED_KEYS", repr(keys))
e = e.replace("github.event_name", repr(event)).replace("github.ref", repr(ref))
e = re.sub(r"(vars|secrets)\.\w+", "\"\"", e)
e = e.replace("&&", " and ").replace("||", " or ")
allowed = r"(\s|and|or|\(|\)|==|!=|\x27[A-Za-z0-9_/.-]*\x27)*"
if not re.fullmatch(allowed, e):
    print("refused"); sys.exit(0)
print(1 if eval(e, {"__builtins__": {}}, {}) else 0)
' "$cond" "$2" "${3:-push}" "${4:-refs/heads/main}"
}

fails=0
check() { # check <label> <got> <want>
  if [[ "$2" == "$3" ]]; then echo "ok: $1"; else echo "FAIL: $1 (got $2, want $3)"; fails=$((fails + 1)); fi
}

check "key unset: build-release is skipped" "$(runs build-release "")" 0
check "key unset: release-keys-notice runs" "$(runs release-keys-notice "")" 1
check "key set: build-release runs" "$(runs build-release x)" 1
check "key set: release-keys-notice is skipped" "$(runs release-keys-notice x)" 0

# The gate must not widen the event or branch condition: with the key set, a
# pull request or a push to another branch builds no release and prints no notice.
check "key set, pull_request: build-release is skipped" "$(runs build-release x pull_request refs/pull/1/merge)" 0
check "key set, pull_request: release-keys-notice is skipped" "$(runs release-keys-notice x pull_request refs/pull/1/merge)" 0
check "key unset, pull_request: release-keys-notice is skipped" "$(runs release-keys-notice "" pull_request refs/pull/1/merge)" 0
check "key set, push to a branch: build-release is skipped" "$(runs build-release x push refs/heads/topic)" 0
check "key unset, push to a branch: release-keys-notice is skipped" "$(runs release-keys-notice "" push refs/heads/topic)" 0
check "key set, push to a branch: release-keys-notice is skipped" "$(runs release-keys-notice x push refs/heads/topic)" 0

notice="$(yq -r '.jobs."release-keys-notice".steps[].run // ""' "$ci")"
if [[ "$notice" == *"::notice"* ]]; then echo "ok: the notice step prints ::notice"; else echo "FAIL: the notice step does not print ::notice"; fails=$((fails + 1)); fi

# reached <keys> <signing> <results>: the jobs after a push to main that run,
# following `needs`. A job without always() or !cancelled() needs every needed
# job to have succeeded. <results> is "name=result" words for jobs that ran and
# did not succeed.
reached() {
  yq -o=json '.jobs' "$ci" | python3 -I -c '
import json, re, sys
jobs = json.load(sys.stdin)
keys, signing, forced = sys.argv[1], sys.argv[2], dict(w.split("=") for w in sys.argv[3].split())
res = {}
while len(res) < len(jobs):
    for name, job in jobs.items():
        needs = job.get("needs", [])
        needs = [needs] if isinstance(needs, str) else needs
        if name in res or any(n not in res for n in needs):
            continue
        e = " ".join(str(job.get("if", "True")).split())
        status = "always()" in e or "!cancelled()" in e
        e = e.replace("always()", "True").replace("!cancelled()", "True")
        e = re.sub(r"needs\.([\w-]+)\.result", lambda m: repr(res[m.group(1)]), e)
        e = e.replace("vars.USHER_TRUSTED_KEYS", repr(keys)).replace("vars.SIGNING_ENABLED", repr(signing))
        e = e.replace("github.event_name", repr("push")).replace("github.ref", repr("refs/heads/main"))
        e = e.replace("&&", " and ").replace("||", " or ")
        if not re.fullmatch(r"(\s|True|False|and|or|\(|\)|==|!=|\x27[\w/.-]*\x27)*", e):
            sys.exit("refused expression in %s: %s" % (name, e))
        ok = (status or all(res[n] == "success" for n in needs)) and eval(e, {"__builtins__": {}}, {})
        res[name] = forced.get(name, "success") if ok else "skipped"
print(" ".join(n for n in jobs if res[n] != "skipped"))
' "$1" "$2" "${3:-}"
}
has() { [[ " $1 " == *" $2 "* ]] && echo 1 || echo 0; }
publishing=(build-release sign-and-notarize create-release attest-release publish-release)

# Nothing publishes, and the tap is not touched, while the key list is unset,
# even with signing switched on.
unset_run="$(reached "" true)"
for j in "${publishing[@]}"; do
  check "key unset, signing on: $j does not run" "$(has "$unset_run" "$j")" 0
done
for j in $unset_run; do
  body="$(yq -o=json ".jobs.\"$j\"" "$ci")"
  check "key unset: $j has no write permission, gh release or tap" \
    "$(grep -cE '"write"|gh release|homebrew-tap|HOMEBREW_TAP' <<<"$body" || true)" 0
done
check "the tap is not named anywhere in the workflow" "$(grep -ciE 'homebrew-tap|HOMEBREW_TAP' "$ci" || true)" 0

# With the key list set, the release needs signing to be complete.
signing_names=(APPLE_CERTIFICATE_P12 APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY
  APPLE_NOTARIZATION_APPLE_ID APPLE_NOTARIZATION_PASSWORD APPLE_NOTARIZATION_TEAM_ID)
gate=release-signing-gate
check "key unset: the signing gate does not run" "$(has "$unset_run" "$gate")" 0
full_run="$(reached x true)"
for j in "$gate" "${publishing[@]}"; do
  check "key set, signing on: $j runs" "$(has "$full_run" "$j")" 1
done
for case_ in "x '' $gate=failure" "x true $gate=failure"; do
  eval "set -- $case_"
  stopped="$(reached "$1" "$2" "$3")"
  for j in "${publishing[@]}"; do
    check "signing gate failed (SIGNING_ENABLED='$2'): $j does not run" "$(has "$stopped" "$j")" 0
  done
done
for bad in failure skipped; do
  if [[ "$bad" == failure ]]; then stopped="$(reached x true sign-and-notarize=failure)"
  else stopped="$(reached x false)"; fi
  for j in create-release attest-release publish-release; do
    check "signing $bad: $j does not run" "$(has "$stopped" "$j")" 0
  done
done

# The gate's own step: it fails, naming what is missing, before anything is built.
script="$(yq -r ".jobs.\"$gate\".steps[] | select(has(\"run\")) | .run" "$ci" 2>/dev/null || true)"
check "the gate uses the release environment" "$(yq -r ".jobs.\"$gate\".environment // \"\"" "$ci")" release
for n in SIGNING_ENABLED "${signing_names[@]}"; do
  src=secrets; [[ "$n" == SIGNING_ENABLED ]] && src=vars
  check "the gate reads $n from $src" \
    "$(yq -r ".jobs.\"$gate\".steps[].env.$n // \"\"" "$ci" | grep . || true)" "\${{ $src.$n }}"
done
gate_run() { # gate_run <name to spoil> <value>: prints "<rc> <output>"
  local args=(SIGNING_ENABLED=true) n out rc=0
  for n in "${signing_names[@]}"; do args+=("$n=set"); done
  [[ -z "$1" ]] || args+=("$1=$2")
  out="$(env -i PATH="$PATH" "${args[@]}" bash --noprofile --norc -eo pipefail -c "$script" 2>&1)" || rc=$?
  printf '%s %s' "$rc" "$out"
}
full="$(gate_run "" "")"
check "the gate passes with everything set" "$([[ -n "$script" && "${full%% *}" == 0 ]] && echo 1 || echo 0)" 1
for n in "${signing_names[@]}" SIGNING_ENABLED; do
  values=(""); [[ "$n" == SIGNING_ENABLED ]] && values=("" false TRUE)
  for v in "${values[@]}"; do
    got="$(gate_run "$n" "$v")"
    check "the gate refuses $n='$v' and names it" \
      "$([[ "${got%% *}" != 0 && "$got" == *"::error"*"$n"* ]] && echo 1 || echo 0)" 1
  done
done

# The Notarize step passes only on a zero exit and a status of exactly
# "Accepted". It is run with stand-ins for ditto and xcrun.
notarize="$(yq -r '.jobs."sign-and-notarize".steps[] | select(.name == "Notarize") | .run' "$ci")"
[[ -n "$notarize" ]] || { echo "no Notarize step" >&2; exit 2; }
stubs="$(mktemp -d)"
trap 'rm -rf "$stubs"' EXIT
printf '#!/usr/bin/env bash\nexit 0\n' > "$stubs/ditto"
printf '#!/usr/bin/env bash\n[[ " $* " == *" --output-format json "* ]] || exit 64\nprintf %%s "$STUB_OUT"\nprintf %%s "${STUB_ERR:-}" >&2\nexit "$STUB_RC"\n' > "$stubs/xcrun"
chmod +x "$stubs/ditto" "$stubs/xcrun"
notarize_run() { # notarize_run <xcrun stdout> <xcrun rc>: prints "<rc> <output>"
  local out rc=0
  out="$(cd "$stubs" && env -i PATH="$stubs:$PATH" STUB_OUT="$1" STUB_RC="$2" STUB_ERR=stderr-marker \
    APPLE_NOTARIZATION_APPLE_ID=cred-apple-id APPLE_NOTARIZATION_PASSWORD=cred-password \
    APPLE_NOTARIZATION_TEAM_ID=cred-team bash --noprofile --norc -eo pipefail -c "$notarize" 2>&1)" || rc=$?
  printf '%s %s' "$rc" "$out"
}
answer() { printf '{"id":"sub-123","status":"%s"}' "$1"; }
got="$(notarize_run "$(answer Accepted)" 0)"
check "notarize: Accepted passes" "${got%% *}" 0
check "notarize: prints the status and submission id" "$([[ "$got" == *Accepted* && "$got" == *sub-123* ]] && echo 1 || echo 0)" 1
check "notarize: prints no credential" "$([[ "$got" == *cred-* ]] && echo 1 || echo 0)" 0
refuses() { # refuses <label> <stdout> <rc>
  local got; got="$(notarize_run "$2" "$3")"
  check "notarize: $1 fails with an error" "$([[ "${got%% *}" != 0 && "$got" == *"::error"* && "$got" != *cred-* ]] && echo 1 || echo 0)" 1
}
refuses "Invalid" "$(answer Invalid)" 0
refuses "Rejected" "$(answer Rejected)" 0
refuses "In Progress" "$(answer 'In Progress')" 0
refuses "empty output" "" 0
refuses "broken output" '{"id":"sub-123","status":"Accep' 0
refuses "a nonzero exit with Accepted" "$(answer Accepted)" 1
refuses "a nonzero exit with no output" "" 69

# The signing gate's own event and branch condition.
check "gate: push to main with the key runs" "$(runs release-signing-gate x)" 1
check "gate: dispatch on main with the key runs" "$(runs release-signing-gate x workflow_dispatch)" 1
check "gate: pull_request is skipped" "$(runs release-signing-gate x pull_request refs/pull/1/merge)" 0
check "gate: push to a branch is skipped" "$(runs release-signing-gate x push refs/heads/topic)" 0
check "gate: dispatch on a branch is skipped" "$(runs release-signing-gate x workflow_dispatch refs/heads/topic)" 0

# Both jobs that take the macOS binary take the signed artifact.
signed=signed-binaries-darwin-arm64
check "sign-and-notarize uploads $signed" \
  "$(yq -r '.jobs."sign-and-notarize".steps[] | select(.uses == "actions/upload-artifact@*") | .with.name' "$ci")" "$signed"
for j in create-release attest-release; do
  check "$j downloads $signed as its macOS binary" \
    "$(yq -r ".jobs.\"$j\".steps[] | select(.name == \"Download macOS arm64\") | .with.name" "$ci")" "$signed"
done

# One JSON object whose status string is exactly Accepted, and nothing else.
ok_answer="$(answer Accepted)"
refuses "a second document after Accepted" "$ok_answer {}" 0
refuses "garbage after Accepted" "$ok_answer garbage" 0
refuses "an unfinished document after Accepted" "$ok_answer {\"status\":" 0
refuses "a status with a trailing newline" '{"id":"sub-123","status":"Accepted\n"}' 0
refuses "a nested status only" '{"id":"sub-123","x":{"status":"Accepted"}}' 0
refuses "an array" "[$ok_answer]" 0
refuses "a bare string" '"Accepted"' 0
refuses "a non-string status" '{"id":"sub-123","status":["Accepted"]}' 0
for bad in "$(answer Invalid)" '{"id":"bad id marker","status":"marker-status"}'; do
  got="$(notarize_run "$bad" 0)"
  check "notarize: a failure prints fixed text only" \
    "$([[ "$got" == *marker* || "$got" == *Invalid* ]] && echo 1 || echo 0)" 0
done
got="$(notarize_run "$(answer Invalid)" 0)"
check "notarize: a refusal prints a well formed submission id" "$([[ "$got" == *sub-123* ]] && echo 1 || echo 0)" 1
got="$(notarize_run '{"id":"bad id\nmarker","status":"Accepted"}' 0)"
check "notarize: an unexpected id is not printed" "$([[ "${got%% *}" == 0 && "$got" != *marker* ]] && echo 1 || echo 0)" 1
got="$(notarize_run "$ok_answer" 0)"
check "notarize: tool diagnostics are not printed" "$([[ "$got" == *stderr-marker* ]] && echo 1 || echo 0)" 0

# Every job that changes a release checks the key list again before it acts.
step='Require the trusted key list'
for j in create-release attest-release publish-release; do
  at="$(yq -r ".jobs.\"$j\".steps | to_entries | .[] | select(.value.name == \"$step\") | .key" "$ci")"
  check "$j checks the key list before its other steps" "${at:-none}" 1
  check "$j reads the key list from the variable" \
    "$(yq -r ".jobs.\"$j\".steps[] | select(.name == \"$step\") | .env.USHER_TRUSTED_KEYS" "$ci")" '${{ vars.USHER_TRUSTED_KEYS }}'
  body="$(yq -r ".jobs.\"$j\".steps[] | select(.name == \"$step\") | .run" "$ci")"
  rc=0; out="$(env -i PATH="$PATH" USHER_TRUSTED_KEYS= bash --noprofile --norc -eo pipefail -c "$body" 2>&1)" || rc=$?
  check "$j refuses an empty key list" "$([[ "$rc" != 0 && "$out" == *"::error"* ]] && echo 1 || echo 0)" 1
  rc=0; env -i PATH="$PATH" USHER_TRUSTED_KEYS=x bash --noprofile --norc -eo pipefail -c "${body:-false}" >/dev/null 2>&1 || rc=$?
  check "$j goes on with a key list" "$rc" 0
done

[[ "$fails" -eq 0 ]] || { echo "$fails check(s) failed" >&2; exit 1; }
echo "all release-keys gate checks passed"
