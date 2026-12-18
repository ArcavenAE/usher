#!/usr/bin/env bash
# Tests .github/workflows/release-verify.yml. The workflow no longer reads the
# homebrew-tap CI, because that run cannot be tied to a release (the tap's
# formula-sync commits start no CI run), so a check on it claimed more than it
# proved. These cases hold the workflow to that: no step reads tap CI, its
# header and job name do not claim to verify a release or the tap, and no job
# runs for a pull-request CI run.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
workflow="$root/.github/workflows/release-verify.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }
[[ -s "$workflow" ]] || { echo "workflow not found: $workflow" >&2; exit 2; }

failures=0

# No step may read the tap's CI, and nothing may claim to verify a release or
# the tap. The match is on the words the old step and header used.
claims="$(grep -inE 'homebrew-tap|gh run list|verify homebrew tap|verifies that|verif(y|ies) .*(release|tap)|tap ci' "$workflow" || true)"
if [[ -z "$claims" ]]; then
  echo "ok   - no step reads the tap's CI and nothing claims to verify a release or the tap"
else
  echo "FAIL - no step reads the tap's CI and nothing claims to verify a release or the tap"
  printf '%s\n' "$claims" | sed 's/^/       /'
  failures=$((failures + 1))
fi

# The job must not run for a pull-request CI run: the trigger fires after every
# CI run, and a tap that is red for its own reasons must not turn a usher PR
# red. The condition has to skip a run whose event is pull_request: it compares
# the triggering run's event with `!= 'pull_request'` or `== 'push'`. A condition
# that names pull_request the wrong way round runs only for pull requests, so
# the check reads the comparison, not the words.
excludes_pull_requests() { # excludes_pull_requests <condition>
  [[ "$1" =~ github\.event\.workflow_run\.event[[:space:]]*!=[[:space:]]*\'pull_request\' ||
     "$1" =~ github\.event\.workflow_run\.event[[:space:]]*==[[:space:]]*\'push\' ]]
}
check() { # check <description> <command...>: ok when the command succeeds
  local what="$1"; shift
  if "$@"; then
    echo "ok   - $what"
  else
    echo "FAIL - $what"
    failures=$((failures + 1))
  fi
}
check "the condition check accepts event != 'pull_request'" \
  excludes_pull_requests "github.event.workflow_run.event != 'pull_request' && x"
check "the condition check accepts event == 'push'" \
  excludes_pull_requests "github.event.workflow_run.event == 'push'"
if excludes_pull_requests "github.event.workflow_run.event == 'pull_request'"; then
  echo "FAIL - the condition check rejects an inverted event == 'pull_request'"
  failures=$((failures + 1))
else
  echo "ok   - the condition check rejects an inverted event == 'pull_request'"
fi
while IFS=$'\t' read -r job cond; do
  check "job $job excludes CI runs of pull requests (condition: $cond)" \
    excludes_pull_requests "$cond"
done < <(yq -r '.jobs | to_entries[] | [.key, (.value.if // "")] | @tsv' "$workflow")

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-verify checks passed"
