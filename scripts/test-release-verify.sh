#!/usr/bin/env bash
# Tests the "Check tap CI status" step of .github/workflows/release-verify.yml.
# The step's run block is pulled out of the workflow and run under a stand-in
# `gh` on PATH, so no network or token is needed. A check that cannot fail is
# the same as a check never run, so each case states whether the step must
# exit nonzero. The step runs under `bash --noprofile --norc -eo pipefail`,
# the shell GitHub Actions uses for `shell: bash`.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
workflow="$root/.github/workflows/release-verify.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }

scratch="$(mktemp -d)"
step="$scratch/step.sh"
yq -r '.jobs."verify-tap".steps[] | select(.name == "Check tap CI status") | .run' \
  "$workflow" > "$step"
[[ -s "$step" ]] || { echo "step 'Check tap CI status' not found" >&2; exit 2; }

mkdir -p "$scratch/bin"
cat > "$scratch/bin/gh" <<'STUB'
#!/usr/bin/env bash
# Stand-in for gh. FAKE_GH_MODE picks the behavior; every call is logged.
printf '%s\n' "$*" >> "$FAKE_GH_LOG"
case "$FAKE_GH_MODE" in
  error) echo "gh: HTTP 401: Bad credentials" >&2; exit 1 ;;
  empty) echo '[]' ;;
  pending) echo '[{"status":"in_progress","conclusion":null,"headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]' ;;
  pending_then_success)
    calls="$(wc -l < "$FAKE_GH_LOG")"
    if [[ "$calls" -lt 2 ]]; then
      echo '[{"status":"in_progress","conclusion":null,"headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]'
    else
      echo '[{"status":"completed","conclusion":"success","headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]'
    fi ;;
  cancelled) echo '[{"status":"completed","conclusion":"cancelled","headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]' ;;
  success) echo '[{"status":"completed","conclusion":"success","headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]' ;;
  failure) echo '[{"status":"completed","conclusion":"failure","headBranch":"main","createdAt":"2026-12-18T00:00:00Z"}]' ;;
esac
STUB
chmod +x "$scratch/bin/gh"

failures=0
n=0

run_step() { # run_step <mode>; sets rc, out
  n=$((n + 1))
  : > "$scratch/gh.log"
  rc=0
  out="$(PATH="$scratch/bin:$PATH" FAKE_GH_MODE="$1" FAKE_GH_LOG="$scratch/gh.log" \
    GH_TOKEN=stub TAP_POLL_TRIES=3 TAP_POLL_SECONDS=0 \
    bash --noprofile --norc -eo pipefail "$step" 2>&1)" || rc=$?
}

expect() { # expect <pass|fail> <mode> <description>
  local want="$1" mode="$2" what="$3"
  run_step "$mode"
  if [[ "$want" == pass && "$rc" -eq 0 ]] || [[ "$want" == fail && "$rc" -ne 0 ]]; then
    echo "ok   - $what"
  else
    echo "FAIL - $what (wanted step to $want, exit was $rc)"
    printf '%s\n' "$out" | sed 's/^/       /'
    failures=$((failures + 1))
  fi
}

expect pass success "tap CI success passes (positive control)"
expect fail error   "a gh error fails the step"
expect fail empty   "no tap CI runs found fails the step"
expect fail failure "a failed tap CI run fails the step"
expect fail cancelled "a cancelled tap CI run fails the step"
expect fail pending "a tap CI run that stays in progress fails after the bound"
expect pass pending_then_success "a tap CI run in progress that then succeeds passes"

run_step success
if grep -qx -- 'run list --repo arcavenae/homebrew-tap --workflow CI --branch main --event push --limit 1 --json status,conclusion,headBranch,createdAt' "$scratch/gh.log"; then
  echo "ok   - the run query pins workflow CI, branch main and event push"
else
  echo "FAIL - the run query pins workflow CI, branch main and event push (gh was called with: $(head -n 1 "$scratch/gh.log"))"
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
cond="$(yq -r '.jobs."verify-tap".if' "$workflow")"
check "the job condition excludes CI runs of pull requests (condition: $cond)" \
  excludes_pull_requests "$cond"

# The test must remove its scratch directory. A nested run of this script, with a
# recording stand-in for mktemp first on PATH, must leave no directory behind.
# The outer probe directory is this check's own scratch and is removed at exit,
# together with anything the nested run recorded and left.
if [[ -z "${RELEASE_VERIFY_NESTED:-}" ]]; then
  probe="$(mktemp -d)"
  trap 'while IFS= read -r made; do rm -rf "$made"; done < "$probe/made" 2>/dev/null; rm -rf "$probe"' EXIT
  mkdir -p "$probe/bin"
  : > "$probe/made"
  cat > "$probe/bin/mktemp" <<'MKTEMP'
#!/usr/bin/env bash
dir="$(/usr/bin/mktemp "$@")" || exit
printf '%s\n' "$dir" >> "$MKTEMP_RECORD"
printf '%s\n' "$dir"
MKTEMP
  chmod +x "$probe/bin/mktemp"
  PATH="$probe/bin:$PATH" MKTEMP_RECORD="$probe/made" RELEASE_VERIFY_NESTED=1 "$0" >/dev/null 2>&1 || true
  left=""
  while IFS= read -r made; do
    [[ -d "$made" ]] && left="$left $made"
  done < "$probe/made"
  if [[ -s "$probe/made" && -z "$left" ]]; then
    echo "ok   - the test removes its scratch directory"
  else
    echo "FAIL - the test removes its scratch directory (left:${left:- nothing recorded})"
    failures=$((failures + 1))
  fi
fi

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-verify checks passed"
