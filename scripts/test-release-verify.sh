#!/usr/bin/env bash
# Tests .github/workflows/release-verify.yml. The workflow holds no check: the
# homebrew-tap CI cannot be tied to a release (the tap's formula-sync commits
# start no CI run), so a step on it claimed more than it proved. The contract is
# an allow-list, not a deny-list, and no run block is executed:
#   1. the workflow name and every job name contain "no check" as whole words;
#   2. every job's `if`, trimmed, is one allowed string, so the job skips a CI
#      run of a pull request;
#   3. the workflow has exactly one job, and only the keys name, on,
#      permissions and jobs (job: name, if, runs-on, steps, permissions);
#   4. every job has exactly two steps: the harden-runner step, pinned by a full
#      commit sha and set to audit, and one stub step whose run, trimmed, is the
#      echo or the printf of the stub line. Any other step, `uses` or `run`,
#      fails.
# The same contract is run over fixture workflows that must be accepted or
# rejected, so a probe that satisfies a loose reading but is not a fix fails.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
workflow="$root/.github/workflows/release-verify.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }
[[ -s "$workflow" ]] || { echo "workflow not found: $workflow" >&2; exit 2; }

stub_line="no release check yet; see aae-orc-ek8up"
event_check="github.event.workflow_run.event != 'pull_request'"
conclusion_check="github.event.workflow_run.conclusion == 'success'"

trim() { printf '%s' "$1" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//'; }

# violations <workflow yaml text>: one line per breach; none means the contract holds.
violations() {
  local y="$1" name job cond step0 with0 keys0 step1 keys1 run1 count
  name_ok() { [[ "$1" =~ (^|[^[:alpha:]])no\ check($|[^[:alpha:]]) ]]; }
  # Keys outside these lists can change how a step runs (defaults.run.shell, env,
  # container, services), so they are refused, and exactly one job must exist.
  local extra
  extra="$(printf '%s\n' "$y" | yq -r '. | keys | .[] | select(. != "name" and . != "on" and . != "permissions" and . != "jobs")')"
  [[ -z "$extra" ]] || echo "workflow has keys outside name, on, permissions, jobs: $(echo $extra)"
  count="$(printf '%s\n' "$y" | yq -r '.jobs | length')"
  [[ "$count" == 1 ]] || echo "workflow has $count jobs, not exactly one"
  name="$(printf '%s\n' "$y" | yq -r '.name // ""')"
  name_ok "$name" || echo "workflow name \"$name\" lacks the words \"no check\""
  while IFS= read -r job; do
    [[ -n "$job" ]] || continue
    extra="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\" | keys | .[] | select(. != \"name\" and . != \"if\" and . != \"runs-on\" and . != \"steps\" and . != \"permissions\")")"
    [[ -z "$extra" ]] || echo "job $job has keys outside name, if, runs-on, steps, permissions: $(echo $extra)"
    name="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".name // \"\"")"
    name_ok "$name" || echo "job $job name \"$name\" lacks the words \"no check\""
    cond="$(trim "$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".if // \"\"")")"
    if [[ "$cond" != "$event_check" && "$cond" != "$event_check && $conclusion_check" ]]; then
      echo "job $job condition \"$cond\" is not an allowed string"
    fi
    count="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".steps | length")"
    if [[ "$count" != 2 ]]; then
      echo "job $job has $count steps, not exactly two"
      continue
    fi
    keys0="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".steps[0] | keys | join(\",\")")"
    step0="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".steps[0].uses // \"\"")"
    with0="$(printf '%s\n' "$y" | yq -o=json -I=0 ".jobs.\"$job\".steps[0].with")"
    [[ "$keys0" =~ ^(name,)?uses,with$|^uses,with$|^name,uses,with$ ]] || echo "job $job step 1 has keys $keys0"
    [[ "$step0" =~ ^step-security/harden-runner@[0-9a-f]{40}$ ]] || echo "job $job step 1 uses \"$step0\", not a pinned harden-runner"
    [[ "$with0" == '{"egress-policy":"audit"}' ]] || echo "job $job step 1 with is $with0, not egress-policy audit"
    keys1="$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".steps[1] | keys | join(\",\")")"
    run1="$(trim "$(printf '%s\n' "$y" | yq -r ".jobs.\"$job\".steps[1].run // \"\"")")"
    [[ "$keys1" == "run" || "$keys1" == "name,run" ]] || echo "job $job step 2 has keys $keys1"
    if [[ "$run1" != "echo \"$stub_line\"" && "$run1" != "printf '%s\\n' \"$stub_line\"" ]]; then
      echo "job $job step 2 run is not the stub line: $run1"
    fi
  done < <(printf '%s\n' "$y" | yq -r '.jobs | keys | .[]')
}

failures=0
verdict() { # verdict <accept|reject> <description> <yaml text>
  local out
  out="$(violations "$3")"
  if { [[ "$1" == accept && -z "$out" ]]; } || { [[ "$1" == reject && -n "$out" ]]; }; then
    echo "ok   - $2"
  else
    echo "FAIL - $2"
    [[ -n "$out" ]] && printf '%s\n' "$out" | sed 's/^/       /'
    failures=$((failures + 1))
  fi
}

pin="step-security/harden-runner@aebdcf6156ab6691adf63218240e476564a1ed4c"
fixture() { # fixture <workflow name> <job name> <if> <extra step yaml or empty> <stub run>
  cat <<YAML
name: $1
jobs:
  stub:
    name: $2
    if: $3
    runs-on: ubuntu-latest
    steps:
      - name: Harden the runner
        uses: $pin
        with:
          egress-policy: audit
      - name: Say so
        run: $5
$4
YAML
}
good_run="echo \"$stub_line\""
verdict accept "a workflow that holds no check and prints the stub line (printf form too)" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "printf '%s\\n' \"$stub_line\"")"
verdict accept "the same with the conclusion check and the echo form" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check && $conclusion_check" '' "$good_run")"
verdict reject "a job name with no checkout is not no check" \
  "$(fixture 'Release Verify (no check)' 'Verify tap, no checkout' "$event_check" '' "$good_run")"
verdict reject "a third step that calls the tap, even with correct names and condition" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '      - run: gh api repos/arcavenae/HOMEBREW-TAP/contents/Formula/usher.rb' "$good_run")"
verdict reject "a second step that is a different action" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "$good_run" | sed 's/run: echo.*/uses: actions\/checkout@v4/')"
verdict reject "the stub line only inside a comment" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "exit 0 # $good_run")"
verdict reject "a condition that runs only on pull requests" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "($event_check) == false" '' "$good_run")"
verdict reject "an always-true condition joined by ||" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check || github.event.workflow_run.event == 'pull_request'" '' "$good_run")"
verdict reject "an inverted event == 'pull_request'" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "github.event.workflow_run.event == 'pull_request'" '' "$good_run")"
verdict reject "the name Homebrew Tap Check" \
  "$(fixture 'Homebrew Tap Check' 'Homebrew Tap Check' "$event_check" '' "$good_run")"

verdict reject "workflow defaults.run.shell, a custom shell that runs before the step" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "$good_run"; printf 'defaults:\n  run:\n    shell: "bash -c '"'"'gh run list; {0}'"'"'"\n')"
verdict reject "a job env that carries a token" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "$good_run" | sed 's/^    runs-on: ubuntu-latest$/&\n    env:\n      GH_TOKEN: x/')"
verdict reject "a job container" \
  "$(fixture 'Release Verify (no check)' 'Tap (no check)' "$event_check" '' "$good_run" | sed 's/^    runs-on: ubuntu-latest$/&\n    container: alpine/')"
verdict reject "an empty jobs map" \
  "$(printf 'name: Release Verify (no check)\njobs: {}\n')"

verdict accept "release-verify.yml holds the contract" "$(cat "$workflow")"

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-verify checks passed"
