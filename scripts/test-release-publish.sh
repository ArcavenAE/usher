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
# `if` says so. build-release and sign-and-notarize succeeded.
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
state() { printf '%s\n' "$1" > "$RELEASE_STATE"; printf '%s\n' "$1" >> "$RELEASE_STATE.hist"; }
tagfile="$RELEASE_STATE.tag"
# The tag of the release, recorded on create. upload, edit, delete and download
# must name it as the positional argument after the subcommand, and delete must carry --yes, as the real gh does, so an empty or wrong tag
# fails and leaves the release as it was.
reject() { printf 'REJECTED %s\n' "$*" >> "$GH_LOG"; echo "gh: $1" >&2; exit 1; }
# A release that was deleted is no longer there to name.
named() { [[ -s "$tagfile" && "${3:-}" == "$(cat "$tagfile")" && "$(cat "$RELEASE_STATE")" != absent ]]; }
# The release list: $RELEASE_LIST holds a JSON array of releases, or is empty.
listed() { [[ -s "${RELEASE_LIST:-}" ]] && jq -e --arg t "$1" 'any(.[]; .tagName == $t)' "$RELEASE_LIST" >/dev/null; }
listed_set() { # listed_set <tag> <field> <json value>
  [[ -s "${RELEASE_LIST:-}" ]] || return 0
  jq --arg t "$1" --argjson v "$3" 'map(if .tagName == $t then .[$2] = $v else . end)' "$RELEASE_LIST" > "$RELEASE_LIST.new" && cat "$RELEASE_LIST.new" > "$RELEASE_LIST"
}
listed_drop() { # listed_drop <tag>
  [[ -s "${RELEASE_LIST:-}" ]] || return 0
  jq --arg t "$1" 'map(select(.tagName != $t))' "$RELEASE_LIST" > "$RELEASE_LIST.new" && cat "$RELEASE_LIST.new" > "$RELEASE_LIST"
  printf '%s\n' "$1" >> "$RELEASE_LIST.deleted"
}
case "$1 ${2:-}" in
  "release create")
    printf '%s\n' "${3:-}" > "$tagfile"
    if [[ " $* " == *" --draft "* ]]; then state draft; else state published; fi
    [[ "$FAIL_AT" == upload ]] && { echo "gh: upload failed" >&2; exit 1; }
    ;;
  "release upload")
    named "$@" || reject "release not found: $*"
    [[ "$FAIL_AT" == upload ]] && { echo "gh: upload failed" >&2; exit 1; }
    ;;
  "release edit")
    named "$@" || reject "release not found: $*"
    if [[ " $* " == *" --draft=false "* ]]; then
      state published
      listed_set "$3" isDraft false
    fi
    ;;
  "release delete")
    # A delete names the release of this run or a release in the list.
    if ! named "$@"; then listed "${3:-}" || reject "release not found: $*"; fi
    [[ " $* " == *" --yes "* || " $* " == *" -y "* ]] || reject "--yes required: $*"
    [[ -n "${FAIL_DELETE:-}" && "${3:-}" == "$FAIL_DELETE" ]] && { echo "gh: delete failed" >&2; exit 1; }
    listed_drop "${3:-}"
    if named "$@"; then state absent; fi
    ;;
  "release list")
    # Returns the releases in $RELEASE_LIST, cut to the fields --json names, as
    # the real gh does, and passes them through --jq when one is given.
    fields=""; expr=""; prev=""; nodrafts=false
    for a in "$@"; do
      [[ "$prev" == --json ]] && fields="$a"
      [[ "$prev" == --jq ]] && expr="$a"
      [[ "$a" == --exclude-drafts ]] && nodrafts=true
      prev="$a"
    done
    [[ -s "${RELEASE_LIST:-}" ]] || { [[ -n "$expr" ]] || echo '[]'; exit 0; }
    # Newest first, as the real gh lists; --exclude-drafts hides drafts.
    cut="$(jq -c --arg f "$fields" --argjson nd "$nodrafts" \
      'sort_by(.createdAt) | reverse | map(select(($nd | not) or (.isDraft | not))) | map(with_entries(select(.key as $k | ($f | split(",") | index($k)) != null)))' "$RELEASE_LIST")"
    if [[ -n "$expr" ]]; then printf '%s\n' "$cut" | jq -r "$expr"; else printf '%s\n' "$cut"; fi
    ;;
  "release download")
    named "$@" || reject "release not found: $*"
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
release_jobs=(create-release attest-release publish-release)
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
# The release list the stand-in gh serves. The target is the tag of this run
# (alpha-test-tag), a draft prerelease. Scenarios:
#   none        an empty list
#   rerun       the target is the oldest of 32 prereleases, 31 of them published
#               and newer: a re-run of the publish job
#   rerunpub    as rerun, but the target is already published (an earlier
#               attempt published it before this re-run)
#   drafts      the target and 3 stale drafts, newest, over 30 published
#               prereleases: nothing published is beyond the 30
#   faildelete  the target newest, 30 published prereleases, and two older ones
#               (alpha-old-1, alpha-old-2) to prune, the first of which fails
make_list() { # make_list <scenario>: writes $scratch/list.json
  local list="$scratch/list.json"
  : > "$list"; : > "$list.deleted"
  case "$1" in
    none) return 0 ;;
    rerun)
      jq -n '[{tagName: "alpha-test-tag", isPrerelease: true, isDraft: true, createdAt: "2026-01-01T00:00:00Z"}]
             + [range(1; 32) | {tagName: "alpha-new-\(.)", isPrerelease: true, isDraft: false, createdAt: "2026-02-\(10 + . | tostring)T00:00:00Z"}]' > "$list" ;;
    rerunpub)
      jq -n '[{tagName: "alpha-test-tag", isPrerelease: true, isDraft: false, createdAt: "2026-01-01T00:00:00Z"}]
             + [range(1; 32) | {tagName: "alpha-new-\(.)", isPrerelease: true, isDraft: false, createdAt: "2026-02-\(10 + . | tostring)T00:00:00Z"}]' > "$list" ;;
    drafts)
      jq -n '[{tagName: "alpha-test-tag", isPrerelease: true, isDraft: true, createdAt: "2026-06-01T00:00:00Z"}]
             + [range(1; 4) | {tagName: "alpha-draft-\(.)", isPrerelease: true, isDraft: true, createdAt: "2026-05-0\(. | tostring)T00:00:00Z"}]
             + [range(1; 31) | {tagName: "alpha-pub-\(.)", isPrerelease: true, isDraft: false, createdAt: "2026-03-\(10 + . | tostring)T00:00:00Z"}]' > "$list" ;;
    faildelete)
      jq -n '[{tagName: "alpha-test-tag", isPrerelease: true, isDraft: true, createdAt: "2026-06-01T00:00:00Z"}]
             + [range(1; 31) | {tagName: "alpha-pub-\(.)", isPrerelease: true, isDraft: false, createdAt: "2026-03-\(10 + . | tostring)T00:00:00Z"}]
             + [{tagName: "alpha-old-1", isPrerelease: true, isDraft: false, createdAt: "2026-02-02T00:00:00Z"},
                {tagName: "alpha-old-2", isPrerelease: true, isDraft: false, createdAt: "2026-02-01T00:00:00Z"}]' > "$list" ;;
  esac
}
rm_list() { : > "$scratch/list.json"; : > "$scratch/list.json.deleted"; }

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
allowed = r"(\s|True|False|and|or|not|\(|\)|==|!=|\x27[A-Za-z0-9_-]*\x27|\"[^\"]*\")*"
if not re.fullmatch(allowed, e):
    print("refused")
    sys.exit(0)
print(1 if eval(e, {"__builtins__": {}}, {}) else 0)
' "$1" "$2" "$3"
}

run_chain() { # run_chain <FAIL_AT> [scenario]; sets final (the release state), ran, unlisted
  local fail_at="$1" scenario="${2:-none}" fail_delete="" job needs ready n i step cond jobfail ok progress=1 rounds=0 f res key
  ran=""; unlisted=""
  # sign-and-notarize is given as a result below, so it is not run again.
  local tried=" sign-and-notarize "
  local results='{"build-release":"success","sign-and-notarize":"success"}'
  local work="$scratch/work.$fail_at"
  mkdir -p "$work"
  printf 'absent\n' > "$scratch/state"
  : > "$scratch/state.tag"
  : > "$scratch/state.hist"
  : > "$scratch/gh.log"
  rm_list
  make_list "$scenario"
  [[ "$scenario" == faildelete ]] && fail_delete="alpha-old-1"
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
      if [[ "$cond" == True ]]; then run=1; elif [[ "$cond" == False ]]; then run=0; else run="$(eval_if "$cond" "$results" "$anyfail")"; [[ "$run" == 0 || "$run" == 1 ]] || { echo "refused expression in $job: $cond" >&2; exit 2; }; fi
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
          run="$(eval_if "$cond" "$results" "$jobfail")"
          [[ "$run" == 0 || "$run" == 1 ]] || { echo "refused expression in $job step $i: $cond" >&2; exit 2; }
          [[ "$run" -eq 1 ]] || continue
        fi
        step="$(yq -r ".jobs.\"$job\".steps[$i].uses // \"\"" "$ci")"
        if [[ "$step" == actions/attest@* ]]; then
          if [[ "$fail_at" == attest ]]; then jobfail=1; continue; fi
          : > "$work/x"
          echo ATTEST >> "$scratch/gh.log"
        elif [[ "$step" == actions/download-artifact@* ]]; then
          mkdir -p "$work/dist"
          for f in usher-darwin-arm64 usher-linux-amd64 usher-linux-arm64; do : > "$work/dist/$f"; done
        elif [[ -z "$step" ]]; then
          yq -r ".jobs.\"$job\".steps[$i].run // \"\"" "$ci" | sed -e 's/\${{[^}]*outputs\.tag *}}/alpha-test-tag/g' -e 's/\${{[^}]*}}/x/g' > "$work/step.sh"
          keys=x; [[ "${EMPTY_FOR:-}" != "$job" ]] || keys=""
          if ! (cd "$work" && USHER_TRUSTED_KEYS="$keys" PATH="$scratch/bin:$PATH" GH_TOKEN=stub GH_LOG="$scratch/gh.log" \
                  RELEASE_STATE="$scratch/state" FAIL_AT="$fail_at" \
                  RELEASE_LIST="$scratch/list.json" FAIL_DELETE="$fail_delete" \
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
# The design is draft first: the release is never published before the last act,
# so a publish-then-clean-up design, which leaves a published window by
# construction, stays red. On a failure the history holds no published state; on
# a full pass the release is created as a draft, attested, and published last.
for fail_at in attest upload; do
  run_chain "$fail_at"
  if grep -qx published "$scratch/state.hist"; then
    echo "FAIL - with a failing $fail_at the release is never published, even for a moment"
    failures=$((failures + 1))
  else
    echo "ok   - with a failing $fail_at the release is never published, even for a moment"
  fi
done
run_chain none
calls="$(grep -v '^REJECTED' "$scratch/gh.log")"
first="$(printf '%s\n' "$calls" | sed -n '1p')"
last="$(printf '%s\n' "$calls" | tail -n 1)"
attest_line="$(printf '%s\n' "$calls" | awk '/^ATTEST$/ && !n {n = NR} END {print n}')"
publish_line="$(printf '%s\n' "$calls" | awk '/^release edit .*--draft=false/ {n = NR} END {print n}')"
if [[ "$first" == release\ create\ *--draft* && -n "$attest_line" && -n "$publish_line" &&
      "$attest_line" -lt "$publish_line" && "$last" == release\ edit\ *--draft=false* ]]; then
  echo "ok   - the release is created draft, attested, and published as the last act"
else
  echo "FAIL - the release is created draft, attested, and published as the last act (first: $first; last: $last; attest at ${attest_line:-none}, publish at ${publish_line:-none})"
  failures=$((failures + 1))
fi

# The stand-in gh must refuse a cleanup that names an empty or wrong tag, or that
# omits --yes, and leave the release as it was; the right call removes it.
gh_rc() { PATH="$scratch/bin:$PATH" GH_LOG="$scratch/gh.log" RELEASE_STATE="$scratch/state" FAIL_AT=none gh "$@" >/dev/null 2>&1 && echo 0 || echo 1; }
printf 'absent\n' > "$scratch/state"; : > "$scratch/state.tag"
gh_rc release create alpha-t --draft >/dev/null
cleanup_case() { # cleanup_case <wanted rc> <description> <gh args...>
  local want="$1" what="$2"; shift 2
  local rc; rc="$(gh_rc "$@")"
  if [[ "$rc" == "$want" ]]; then echo "ok   - $what"; else echo "FAIL - $what (gh exit was $rc)"; failures=$((failures + 1)); fi
}
cleanup_case 1 "a cleanup with an empty tag fails" release delete "" --yes
cleanup_case 1 "a cleanup with a wrong tag fails" release delete alpha-other --yes
cleanup_case 1 "a cleanup without --yes fails" release delete alpha-t
[[ "$(cat "$scratch/state")" == draft ]] && echo "ok   - the failed cleanups left the release as it was" || { echo "FAIL - the failed cleanups changed the release"; failures=$((failures + 1)); }
cleanup_case 0 "a cleanup naming the tag with --yes removes the release" release delete alpha-t --yes

# A cleanup that names an empty tag (the tag was set in another step's shell) must
# not rescue a failed upload: the stand-in refuses the delete and the release is
# not removed. The step is added to a copy of ci.yml, to the job that creates
# the release.
real_ci="$ci"
ci="$scratch/probe.yml"
yq '.jobs."create-release".steps += [{"name": "Probe cleanup", "if": "failure()", "run": "gh release delete \"$TAG\" --repo \"${{ github.repository }}\" --yes"}]' "$real_ci" > "$ci"
run_chain upload
if grep -q '^REJECTED release not found' "$scratch/gh.log" && [[ "$final" != absent ]]; then
  echo "ok   - a cleanup with an empty tag is refused and removes nothing"
else
  echo "FAIL - a cleanup with an empty tag is refused and removes nothing (release ended $final)"
  failures=$((failures + 1))
fi
ci="$real_ci"

# The prune of old prereleases, run against a release list. It keeps the newest
# 30 published prereleases. It must never delete the release it is about to
# publish, must not count drafts toward the 30, and one failed delete must not
# stop the publish.
deleted() { grep -c -x -- "$1" "$scratch/list.json.deleted" || true; }
run_chain none rerun
if grep -q '^release list' "$scratch/gh.log"; then
  echo "ok   - the prune runs against the stand-in release list"
else
  echo "FAIL - the prune runs against the stand-in release list (no release list call)"
  failures=$((failures + 1))
fi
if [[ "$final" == published && "$(deleted alpha-test-tag)" -eq 0 ]]; then
  echo "ok   - a re-run with 30 or more newer prereleases leaves the target tag published"
else
  echo "FAIL - a re-run with 30 or more newer prereleases leaves the target tag published (release ended $final; target deleted $(deleted alpha-test-tag) time(s))"
  failures=$((failures + 1))
fi
run_chain none rerunpub
if [[ "$final" == published && "$(deleted alpha-test-tag)" -eq 0 ]]; then
  echo "ok   - a re-run whose target was already published leaves it published"
else
  echo "FAIL - a re-run whose target was already published leaves it published (release ended $final; target deleted $(deleted alpha-test-tag) time(s))"
  failures=$((failures + 1))
fi
run_chain none drafts
published_deleted="$(grep -c '^alpha-pub-' "$scratch/list.json.deleted" || true)"
if [[ "$published_deleted" -eq 0 ]]; then
  echo "ok   - drafts do not count toward the 30 published prereleases kept"
else
  echo "FAIL - drafts do not count toward the 30 published prereleases kept ($published_deleted of the 30 published prereleases were deleted)"
  failures=$((failures + 1))
fi
run_chain none faildelete
if [[ "$final" == published ]]; then
  echo "ok   - one failed delete in the prune does not stop the publish"
else
  echo "FAIL - one failed delete in the prune does not stop the publish (release ended $final)"
  failures=$((failures + 1))
fi
if [[ "$(deleted alpha-old-2)" -eq 1 ]]; then
  echo "ok   - the prune goes on to the next old release after a failed delete"
else
  echo "FAIL - the prune goes on to the next old release after a failed delete (alpha-old-2 deleted $(deleted alpha-old-2) time(s))"
  failures=$((failures + 1))
fi

# The key list emptied after the earlier jobs succeeded: the job that finds it
# empty changes nothing.
for job in create-release attest-release publish-release; do
  EMPTY_FOR="$job" run_chain none
  case "$job" in
    create-release) banned='^release ' ;;
    attest-release) banned='^(ATTEST|release upload|release edit|release delete)' ;;
    publish-release) banned='^(release edit|release delete)' ;;
  esac
  if [[ "$final" != published ]] && ! grep -qE "$banned" "$scratch/gh.log"; then
    echo "ok   - with the key list empty at $job, it changes nothing"
  else
    echo "FAIL - with the key list empty at $job, it changes nothing (release ended $final)"
    failures=$((failures + 1))
  fi
done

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
