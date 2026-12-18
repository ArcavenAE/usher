#!/usr/bin/env bash
# Tests .github/workflows/release-verify.yml. The workflow holds no check: the
# homebrew-tap CI cannot be tied to a release (the tap's formula-sync commits
# start no CI run), so a step on it claimed more than it proved. The contract,
# each part an exact match and not a deny-list:
#   1. every job's `if`, trimmed, is one allowed string, so the job skips a CI
#      run of a pull request;
#   2. the workflow's name and every job's name contain "no check";
#   3. one step, run as written, prints exactly the stub line on stdout;
#   4. no step reads the tap's CI.
# Each rule has controls that must be accepted or rejected, so a probe that
# satisfies a loose reading but is not a fix fails here.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
workflow="$root/.github/workflows/release-verify.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }
[[ -s "$workflow" ]] || { echo "workflow not found: $workflow" >&2; exit 2; }

failures=0
ok() { echo "ok   - $1"; }
fail() { echo "FAIL - $1"; failures=$((failures + 1)); }
verdict() { # verdict <want accept|reject> <got 0|1> <description>
  if { [[ "$1" == accept ]] && [[ "$2" -eq 0 ]]; } || { [[ "$1" == reject ]] && [[ "$2" -ne 0 ]]; }; then
    ok "$3"
  else
    fail "$3"
  fi
}

# 1. The job condition.
trigger_pr='github.event.workflow_run.event != '"'"'pull_request'"'"
trigger_ok() { # trigger_ok <condition>
  local c
  c="$(printf '%s' "$1" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
  [[ "$c" == "$trigger_pr" || "$c" == "$trigger_pr && github.event.workflow_run.conclusion == 'success'" ]]
}
rc=0; trigger_ok "$trigger_pr" || rc=$?
verdict accept "$rc" "the condition rule accepts the event check alone"
rc=0; trigger_ok "  $trigger_pr && github.event.workflow_run.conclusion == 'success'  " || rc=$?
verdict accept "$rc" "the condition rule accepts the event check with the conclusion check, trimmed"
rc=0; trigger_ok "github.event.workflow_run.event == 'pull_request'" || rc=$?
verdict reject "$rc" "the condition rule rejects an inverted event == 'pull_request'"
rc=0; trigger_ok "$trigger_pr || github.event.workflow_run.event == 'pull_request'" || rc=$?
verdict reject "$rc" "the condition rule rejects an always-true condition joined by ||"
rc=0; trigger_ok "($trigger_pr) == false" || rc=$?
verdict reject "$rc" "the condition rule rejects a condition that runs only on pull requests"
while IFS=$'\t' read -r job cond; do
  rc=0; trigger_ok "$cond" || rc=$?
  verdict accept "$rc" "job $job runs only for non-PR CI runs (condition: $cond)"
done < <(yq -r '.jobs | to_entries[] | [.key, (.value.if // "")] | @tsv' "$workflow")

# 2. The names.
name_ok() { [[ "$1" == *"no check"* ]]; }
rc=0; name_ok "Release Verify (no check)" || rc=$?
verdict accept "$rc" "the name rule accepts a name that says it holds no check"
rc=0; name_ok "Homebrew Tap Check" || rc=$?
verdict reject "$rc" "the name rule rejects \"Homebrew Tap Check\""
while IFS= read -r name; do
  rc=0; name_ok "$name" || rc=$?
  verdict accept "$rc" "the name \"$name\" says it holds no check"
done < <(yq -r '.name, (.jobs[].name // "")' "$workflow")

# 3. The stub step, run as written. Stdout is compared exactly, so the line in a
# comment does not count and printf does.
stub_line="no release check yet; see aae-orc-ek8up"
stub_ok() { # stub_ok <run block>
  local out
  out="$(env -i PATH=/usr/bin:/bin bash --noprofile --norc -eo pipefail -c "$1" 2>/dev/null)" || return 1
  [[ "$out" == "$stub_line" ]]
}
rc=0; stub_ok "echo \"$stub_line\"" || rc=$?
verdict accept "$rc" "the stub rule accepts echo of the line"
rc=0; stub_ok "printf '%s\\n' \"$stub_line\"" || rc=$?
verdict accept "$rc" "the stub rule accepts printf of the line"
rc=0; stub_ok "exit 0 # echo \"$stub_line\"" || rc=$?
verdict reject "$rc" "the stub rule rejects the line inside a comment"
rc=0; stub_ok "echo \"$stub_line and more\"" || rc=$?
verdict reject "$rc" "the stub rule rejects extra text on the line"
found=0
while IFS= read -r run_b64; do
  [[ -n "$run_b64" ]] || continue
  if stub_ok "$(printf '%s' "$run_b64" | base64 -d)"; then found=1; fi
done < <(yq -r '.jobs[].steps[] | select(.run) | .run | @base64' "$workflow")
verdict accept "$((1 - found))" "a step prints exactly \"$stub_line\""

# 4. No step reads the tap's CI.
reads="$(yq -r '.jobs[].steps[].run // ""' "$workflow" | grep -nE 'homebrew-tap|gh run list' || true)"
if [[ -z "$reads" ]]; then
  ok "no step reads the tap's CI"
else
  fail "no step reads the tap's CI"
  printf '%s\n' "$reads" | sed 's/^/       /'
fi

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-verify checks passed"
