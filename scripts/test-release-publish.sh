#!/usr/bin/env bash
# Tests that the release path in .github/workflows/ci.yml never leaves a
# published release behind when a later release step fails. It reads the real
# ci.yml, takes the jobs that depend on build-release (directly or through
# others), and runs their `run` steps in dependency order under a stand-in `gh`
# that models a release as absent, draft or published. `uses:` steps are
# stood in for: actions/attest fails on request, actions/download-artifact
# lays down the three release binaries, anything else does nothing. A job runs
# only when every job it needs succeeded; build-release succeeded and
# sign-and-notarize was skipped.
# Cases: all steps pass (the release ends published), the attestation fails,
# and the upload fails after the release exists; in the last two the release
# must not end published.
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
chain=()
roots=(build-release)
while :; do
  added=0
  while IFS= read -r job; do
    [[ -n "$job" ]] || continue
    [[ " ${chain[*]:-} " == *" $job "* ]] && continue
    # The signing job is modeled as skipped and never run: its steps drive the
    # host keychain and the notary service.
    [[ "$job" == sign-and-notarize ]] && continue
    needs="$(yq -r ".jobs.\"$job\".needs // [] | (select(tag == \"!!seq\") // [.]) | .[]" "$ci" | tr '\n' ' ')"
    for r in "${roots[@]}" ${chain[@]+"${chain[@]}"}; do
      if [[ " $needs " == *" $r "* ]]; then chain+=("$job"); added=1; break; fi
    done
  done < <(yq -r '.jobs | keys | .[]' "$ci")
  [[ "$added" -eq 1 ]] || break
done
[[ "${#chain[@]}" -gt 0 ]] || { echo "no job needs build-release in $ci" >&2; exit 2; }

failures=0
run_chain() { # run_chain <FAIL_AT>; sets final (the release state) and ran
  local fail_at="$1" job needs ready n i step ok progress=1 rounds=0 f
  ran=""
  local done_ok=" build-release sign-and-notarize " tried=" "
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
      ready=1
      for n in $needs; do [[ "$done_ok" == *" $n "* ]] || ready=0; done
      [[ "$ready" -eq 1 ]] || continue
      progress=1
      tried="$tried$job "
      ran="$ran $job"
      ok=1
      n="$(yq -r ".jobs.\"$job\".steps | length" "$ci")"
      for ((i = 0; i < n; i++)); do
        step="$(yq -r ".jobs.\"$job\".steps[$i].uses // \"\"" "$ci")"
        if [[ "$step" == actions/attest@* ]]; then
          if [[ "$fail_at" == attest ]]; then ok=0; break; fi
          : > "$work/x"
        elif [[ "$step" == actions/download-artifact@* ]]; then
          mkdir -p "$work/dist"
          for f in usher-darwin-arm64 usher-linux-amd64 usher-linux-arm64; do : > "$work/dist/$f"; done
        elif [[ -z "$step" ]]; then
          yq -r ".jobs.\"$job\".steps[$i].run // \"\"" "$ci" | sed 's/\${{[^}]*}}/x/g' > "$work/step.sh"
          if ! (cd "$work" && PATH="$scratch/bin:$PATH" GH_TOKEN=stub GH_LOG="$scratch/gh.log" \
                  RELEASE_STATE="$scratch/state" FAIL_AT="$fail_at" \
                  bash --noprofile --norc -eo pipefail step.sh >/dev/null 2>&1); then
            ok=0; break
          fi
        fi
      done
      [[ "$ok" -eq 1 ]] && done_ok="$done_ok$job "
    done
  done
  final="$(cat "$scratch/state")"
}

expect_state() { # expect_state <FAIL_AT> <wanted state> <description>
  run_chain "$1"
  if [[ "$final" == "$2" ]]; then
    echo "ok   - $3"
  else
    echo "FAIL - $3 (release ended $final, wanted $2; jobs run:$ran)"
    failures=$((failures + 1))
  fi
}

expect_state none published "with every step passing, the release ends published"
expect_state attest absent "a failed attestation leaves no published release"
expect_state upload absent "a failed upload leaves no published release"

if [[ "$failures" -ne 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all release-publish checks passed"
