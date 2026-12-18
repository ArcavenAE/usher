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

# A workflow or job name that names a verification (Verify or Verification, in
# either word order) over-claims once no check runs, unless the name says it
# holds no check.
while IFS= read -r name; do
  [[ -n "$name" ]] || continue
  if [[ "$name" =~ [Vv]erif && ! "$name" =~ [Nn]o[[:space:]]+check ]]; then
    echo "FAIL - the name \"$name\" names a verification and does not say it holds no check"
    failures=$((failures + 1))
  else
    echo "ok   - the name \"$name\" does not claim a verification"
  fi
done < <(yq -r '.name, (.jobs[].name // "")' "$workflow")

# One step prints the stub line that points at the ticket for the real check.
stub_line="no release check yet; see aae-orc-ek8up"
if yq -r '.jobs[].steps[].run // ""' "$workflow" | grep -qF -- "echo \"$stub_line\""; then
  echo "ok   - a step prints \"$stub_line\""
else
  echo "FAIL - a step prints \"$stub_line\""
  failures=$((failures + 1))
fi

# The job must not run for a pull-request CI run: the trigger fires after every
# CI run, and a tap that is red for its own reasons must not turn a usher PR
# red. The condition has to skip a run whose event is pull_request: it compares
# the triggering run's event with `!= 'pull_request'` or `== 'push'`. A condition
# that names pull_request the wrong way round runs only for pull requests, so
# the check reads the comparison, not the words.
excludes_pull_requests() { # excludes_pull_requests <condition>
  # An `||` can make the condition true for every run, and a `!` can flip a
  # clause, so a condition that uses either is refused rather than parsed.
  [[ "$1" != *"||"* && ! "$1" =~ \![[:space:]]*\( ]] || return 1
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
reject() { # reject <description> <condition>: ok when the condition check refuses it
  if excludes_pull_requests "$2"; then
    echo "FAIL - the condition check rejects $1"
    failures=$((failures + 1))
  else
    echo "ok   - the condition check rejects $1"
  fi
}
reject "an inverted event == 'pull_request'" \
  "github.event.workflow_run.event == 'pull_request'"
reject "an always-true condition joined by ||" \
  "github.event.workflow_run.event != 'pull_request' || github.event.workflow_run.event == 'pull_request'"
reject "a clause wrapped in !" \
  "!(github.event.workflow_run.event != 'pull_request')"
while IFS=$'\t' read -r job cond; do
  check "job $job excludes CI runs of pull requests (condition: $cond)" \
    excludes_pull_requests "$cond"
done < <(yq -r '.jobs | to_entries[] | [.key, (.value.if // "")] | @tsv' "$workflow")

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-verify checks passed"
