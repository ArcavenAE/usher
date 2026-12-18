#!/usr/bin/env bash
# Tests that the release path in .github/workflows/ci.yml never leaves a
# published release behind when a later release step fails. It reads the real
# ci.yml, takes the jobs that depend on build-release (directly or through
# others), and runs their `run` steps in dependency order under a stand-in `gh`
# that models a release as absent, draft or published. `uses:` steps are
# stood in for: actions/attest fails on request, actions/download-artifact
# lays down the three release binaries, anything else does nothing. A job runs
# only when its own `if` holds (always(), failure(), !cancelled() and needs
# results are read; vars and github values are empty or "x"), so a cleanup job
# runs after a failure; a step runs after an earlier step failed only when its
# `if` says so. build-release succeeded and sign-and-notarize was skipped.
# Only the jobs named in release_jobs are run. Any other job that needs
# build-release and would run a step is a failure, not run.
# Cases: all steps pass (the release ends published), the attestation fails,
# and the upload fails after the release exists; in the last two the release
# must end absent or draft, never published.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
ci="$root/.github/workflows/ci.yml"
command -v yq >/dev/null || { echo "yq is required" >&2; exit 2; }
[[ -s "$ci" ]] || { echo "workflow not found: $ci" >&2; exit 2; }

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/bin"

cat > "$scratch/bin/gh" <<'STUB'
#!/usr/bin/env bash
# Stand-in for gh. $RELEASE_STATE holds absent, draft or published; FAIL_AT is
# none, attest or upload. Every call is logged.
printf '%s\n' "$*" >> "$GH_LOG"
state() { printf '%s\n' "$1" > "$RELEASE_STATE"; }
case "$1 ${2:-}" in
  "release create")
    if [[ " $* " == *" --draft "* ]]; then state draft; else state published; fi
    [[ "$FAIL_AT" == upload ]] && { echo "gh: upload failed" >&2; exit 1; }
    ;;
  "release upload")
    [[ "$FAIL_AT" == upload ]] && { echo "gh: upload failed" >&2; exit 1; }
    ;;
  "release edit")
    if [[ " $* " == *" --draft=false "* ]]; then state published; fi
    ;;
  "release delete") state absent ;;
  "release download")
    dir="."; prev=""
    for a in "$@"; do [[ "$prev" == --dir ]] && dir="$a"; prev="$a"; done
    mkdir -p "$dir"
    for f in usher-darwin-arm64 usher-linux-amd64 usher-linux-arm64; do : > "$dir/$f"; done
    ;;
esac
exit 0
STUB
chmod +x "$scratch/bin/gh"

# The jobs that depend on build-release, closed over `needs`, in file order.
# Jobs the test is allowed to run. A job the fix adds is named here explicitly.
release_jobs=(create-release attest-release)
chain=()
roots=(build-release)
while :; do
  added=0
  while IFS= read -r job; do
    [[ -n "$job" ]] || continue
    [[ " ${chain[*]:-} " == *" $job "* ]] && continue
    needs="$(yq -r ".jobs.\"$job\".needs // [] | (select(tag == \"!!seq\") // [.]) | .[]" "$ci" | tr '\n' ' ')"
    for r in "${roots[@]}" ${chain[@]+"${chain[@]}"}; do
      if [[ " $needs " == *" $r "* ]]; then chain+=("$job"); added=1; break; fi
    done
  done < <(yq -r '.jobs | keys | .[]' "$ci")
  [[ "$added" -eq 1 ]] || break
done
[[ "${#chain[@]}" -gt 0 ]] || { echo "no job needs build-release in $ci" >&2; exit 2; }

failures=0
# eval_if <expression> <results json> <any needed job failed 0|1>: prints 1 or 0.
eval_if() {
  python3 -I -c '
import json, re, sys
e, res, anyfail = sys.argv[1], json.loads(sys.argv[2]), sys.argv[3] == "1"
e = re.sub(r"needs\.([A-Za-z0-9_-]+)\.result", lambda m: repr(res.get(m.group(1), "skipped")), e)
e = re.sub(r"(vars|secrets)\.\w+", "\"\"", e)
e = re.sub(r"github\.[\w.]+", "\"x\"", e)
e = e.replace("!cancelled()", "True").replace("always()", "True").replace("cancelled()", "False")
e = e.replace("failure()", str(anyfail)).replace("success()", str(not anyfail))
e = e.replace("&&", " and ").replace("||", " or ")
e = re.sub(r"!(?!=)", " not ", e)
print(1 if eval(e, {"__builtins__": {}}, {}) else 0)
' "$1" "$2" "$3"
}

run_chain() { # run_chain <FAIL_AT>; sets final (the release state), ran, unlisted
  local fail_at="$1" job needs ready n i step cond jobfail ok progress=1 rounds=0 f res key
  ran=""; unlisted=""
  local tried=" "
  local results='{"build-release":"success","sign-and-notarize":"skipped"}'
  local work="$scratch/work.$fail_at"
  mkdir -p "$work"
  printf 'absent\n' > "$scratch/state"
  : > "$scratch/gh.log"
  while [[ "$progress" -eq 1 && "$rounds" -lt 20 ]]; do
    progress=0
    rounds=$((rounds + 1))
    for job in "${chain[@]}"; do
      [[ "$tried" == *" $job "* ]] && continue
      needs="$(yq -r ".jobs.\"$job\".needs // [] | (select(tag == \"!!seq\") // [.]) | .[]" "$ci")"
      ready=1; ok=1
      for n in $needs; do
        key="$(printf '%s' "$results" | python3 -I -c 'import json,sys;print(json.load(sys.stdin).get(sys.argv[1],""))' "$n")"
        [[ -n "$key" ]] || ready=0
        [[ "$key" == success ]] || ok=0
      done
      [[ "$ready" -eq 1 ]] || continue
      progress=1
      tried="$tried$job "
      cond="$(yq -r ".jobs.\"$job\".if // \"success()\"" "$ci" | tr '\n' ' ')"
      local anyfail=0
      for n in $needs; do
        [[ "$(printf '%s' "$results" | python3 -I -c 'import json,sys;print(json.load(sys.stdin).get(sys.argv[1],""))' "$n")" == failure ]] && anyfail=1
      done
      [[ "$cond" == "success() " ]] && { [[ "$ok" -eq 1 ]] && cond="True" || cond="False"; }
      if [[ "$cond" == True ]]; then run=1; elif [[ "$cond" == False ]]; then run=0; else run="$(eval_if "$cond" "$results" "$anyfail")"; fi
      if [[ "$run" -ne 1 ]]; then
        results="$(printf '%s' "$results" | python3 -I -c 'import json,sys;d=json.load(sys.stdin);d[sys.argv[1]]="skipped";print(json.dumps(d))' "$job")"
        continue
      fi
      if [[ " ${release_jobs[*]} " != *" $job "* ]]; then
        if [[ -n "$(yq -r ".jobs.\"$job\".steps[].run // \"\"" "$ci")" ]]; then unlisted="$unlisted $job"; fi
        results="$(printf '%s' "$results" | python3 -I -c 'import json,sys;d=json.load(sys.stdin);d[sys.argv[1]]="skipped";print(json.dumps(d))' "$job")"
        continue
      fi
      ran="$ran $job"
      jobfail=0
      n="$(yq -r ".jobs.\"$job\".steps | length" "$ci")"
      for ((i = 0; i < n; i++)); do
        cond="$(yq -r ".jobs.\"$job\".steps[$i].if // \"success()\"" "$ci" | tr '\n' ' ')"
        if [[ "$cond" == "success() " ]]; then
          [[ "$jobfail" -eq 0 ]] || continue
        else
          [[ "$(eval_if "$cond" "$results" "$jobfail")" -eq 1 ]] || continue
        fi
        step="$(yq -r ".jobs.\"$job\".steps[$i].uses // \"\"" "$ci")"
        if [[ "$step" == actions/attest@* ]]; then
          if [[ "$fail_at" == attest ]]; then jobfail=1; continue; fi
          : > "$work/x"
        elif [[ "$step" == actions/download-artifact@* ]]; then
          mkdir -p "$work/dist"
          for f in usher-darwin-arm64 usher-linux-amd64 usher-linux-arm64; do : > "$work/dist/$f"; done
        elif [[ -z "$step" ]]; then
          yq -r ".jobs.\"$job\".steps[$i].run // \"\"" "$ci" | sed 's/\${{[^}]*}}/x/g' > "$work/step.sh"
          if ! (cd "$work" && PATH="$scratch/bin:$PATH" GH_TOKEN=stub GH_LOG="$scratch/gh.log" \
                  RELEASE_STATE="$scratch/state" FAIL_AT="$fail_at" \
                  bash --noprofile --norc -eo pipefail step.sh >/dev/null 2>&1); then
            jobfail=1
          fi
        fi
      done
      res=success; [[ "$jobfail" -eq 1 ]] && res=failure
      results="$(printf '%s' "$results" | python3 -I -c 'import json,sys;d=json.load(sys.stdin);d[sys.argv[1]]=sys.argv[2];print(json.dumps(d))' "$job" "$res")"
    done
  done
  final="$(cat "$scratch/state")"
}

expect_state() { # expect_state <FAIL_AT> <wanted: published | unpublished> <description>
  run_chain "$1"
  local good=0
  if [[ "$2" == published && "$final" == published ]]; then good=1; fi
  if [[ "$2" == unpublished && "$final" != published ]]; then good=1; fi
  if [[ "$good" -eq 1 ]]; then
    echo "ok   - $3"
  else
    echo "FAIL - $3 (release ended $final, wanted $2; jobs run:$ran)"
    failures=$((failures + 1))
  fi
}

expect_state none published "with every step passing, the release ends published"
expect_state attest unpublished "a failed attestation leaves nothing published"
expect_state upload unpublished "a failed upload leaves nothing published"
run_chain none
if [[ -z "$unlisted" ]]; then
  echo "ok   - no job outside the release jobs would run a step"
else
  echo "FAIL - no job outside the release jobs would run a step (would run:$unlisted)"
  failures=$((failures + 1))
fi

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-publish checks passed"
