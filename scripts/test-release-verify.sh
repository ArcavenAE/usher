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
if [[ "${1:-}" == api ]]; then
  # The release and the tap's formula for it. FAKE_RELEASE_MODE: pre, stable or
  # none. FAKE_FORMULA_MODE: match, old, wrongsha or none.
  tag="alpha-20261218-121156-abc1234"
  old="alpha-20261117-144748-f779cf7"
  case "$*" in
    *releases*)
      [[ "$FAKE_RELEASE_MODE" == none ]] && { echo '[]'; exit 0; }
      pre=true; [[ "$FAKE_RELEASE_MODE" == stable ]] && pre=false
      printf '[{"tag_name":"%s","prerelease":%s,"target_commitish":"%s","assets":[{"name":"usher-darwin-arm64","digest":"sha256:%s"},{"name":"usher-linux-amd64","digest":"sha256:%s"}]}]\n' \
        "$tag" "$pre" "$RELEASE_SHA" "$(printf 'a%.0s' {1..64})" "$(printf 'b%.0s' {1..64})" ;;
    *Formula/usher.rb*)
      [[ "$FAKE_FORMULA_MODE" == none ]] && { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
      t="$tag"; [[ "$FAKE_FORMULA_MODE" == old ]] && t="$old"
      sa="$(printf 'a%.0s' {1..64})"; sb="$(printf 'b%.0s' {1..64})"
      [[ "$FAKE_FORMULA_MODE" == wrongsha ]] && sb="$(printf 'c%.0s' {1..64})"
      printf 'class Usher < Formula\n  version "0.1.0-%s"\n' "$t"
      printf '  if OS.mac?\n    url "https://github.com/ArcavenAE/usher/releases/download/%s/usher-darwin-arm64"\n    sha256 "%s"\n' "$t" "$sa"
      printf '  elsif OS.linux?\n    url "https://github.com/ArcavenAE/usher/releases/download/%s/usher-linux-amd64"\n    sha256 "%s"\n  end\nend\n' "$t" "$sb" ;;
  esac
  exit 0
fi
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
    RELEASE_SHA=0123456789abcdef0123456789abcdef01234567 GITHUB_REPOSITORY=ArcavenAE/usher \
    FAKE_RELEASE_MODE="${FAKE_RELEASE_MODE:-pre}" FAKE_FORMULA_MODE="${FAKE_FORMULA_MODE:-match}" \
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

# The step verifies the formula the release produced, not the tap's own CI: the
# tap's formula-sync commits start no CI run, so a CI run cannot be tied to a
# release. The step reads usher's formula on the tap's main, requires the tag of
# this release in its version and urls and each url's sha256 to equal the digest
# of the release asset of that name, and polls to a bound. A pre-release whose
# formula does not name its tag is skipped, never failed; a stable release is
# held to the poll bound.
formula_case() { # formula_case <pass|fail> <release mode> <formula mode> <needle> <description>
  local want="$1" release="$2" formula="$3" needle="$4" what="$5"
  FAKE_RELEASE_MODE="$release" FAKE_FORMULA_MODE="$formula" run_step release_check
  local ok=1
  if [[ "$want" == pass && "$rc" -ne 0 ]] || [[ "$want" == fail && "$rc" -eq 0 ]]; then ok=0; fi
  printf '%s\n' "$out" | grep -qF -- "$needle" || ok=0
  if [[ "$ok" -eq 1 ]]; then
    echo "ok   - $what"
  else
    echo "FAIL - $what (wanted step to $want with output containing: $needle; exit was $rc)"
    printf '%s\n' "$out" | sed 's/^/       /'
    failures=$((failures + 1))
  fi
}

formula_case pass pre match "formula matches release alpha-20261218-121156-abc1234" \
  "a formula naming this release with the asset digests passes (positive control)"
formula_case fail stable old "formula does not name release alpha-20261218-121156-abc1234" \
  "a stable release whose formula names an earlier release fails after the poll bound"
formula_case pass pre old "no formula for a pre-release" \
  "a pre-release with an older formula present is skipped, not failed"
formula_case fail pre wrongsha "sha256 mismatch for usher-linux-amd64" \
  "a formula whose sha256 differs from the release asset fails"
formula_case pass pre none "no formula for a pre-release" \
  "a pre-release with no formula is skipped, not failed"
formula_case fail stable none "formula not found" \
  "a stable release with no formula fails"
formula_case pass none match "no release for this commit" \
  "a commit that cut no release is skipped"

# The job must not run for a pull-request CI run: the trigger fires after every
# CI run, and a tap that is red for its own reasons must not turn a usher PR
# red. The job condition has to name the triggering run's event and exclude
# pull_request.
cond="$(yq -r '.jobs."verify-tap".if' "$workflow")"
if [[ "$cond" == *"github.event.workflow_run.event"* && "$cond" == *"pull_request"* ]]; then
  echo "ok   - the job condition excludes CI runs of pull requests"
else
  echo "FAIL - the job condition excludes CI runs of pull requests (condition was: $cond)"
  failures=$((failures + 1))
fi

# The test must remove its scratch directory. A nested run of this script, with a
# recording stand-in for mktemp first on PATH, must leave no directory behind.
if [[ -z "${RELEASE_VERIFY_NESTED:-}" ]]; then
  probe="$(mktemp -d)"
  mkdir -p "$probe/bin"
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
