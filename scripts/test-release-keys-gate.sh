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

# runs <job> <value of USHER_TRUSTED_KEYS>: prints 1 if the job's `if` holds for
# a push to main, 0 if not, "missing" if the job does not exist, and "refused"
# for an expression this evaluator does not read.
runs() {
  local cond
  cond="$(yq -r ".jobs.\"$1\".if // \"__none__\"" "$ci" | tr '\n' ' ')"
  [[ "$(yq -r ".jobs | has(\"$1\")" "$ci")" == true ]] || { echo missing; return 0; }
  python3 -I -c '
import re, sys
e, keys = sys.argv[1], sys.argv[2]
if e.strip() == "__none__":
    print(1); sys.exit(0)
e = e.replace("vars.USHER_TRUSTED_KEYS", repr(keys))
e = e.replace("github.event_name", repr("push")).replace("github.ref", repr("refs/heads/main"))
e = re.sub(r"(vars|secrets)\.\w+", "\"\"", e)
e = e.replace("&&", " and ").replace("||", " or ")
allowed = r"(\s|and|or|\(|\)|==|!=|\x27[A-Za-z0-9_/.-]*\x27)*"
if not re.fullmatch(allowed, e):
    print("refused"); sys.exit(0)
print(1 if eval(e, {"__builtins__": {}}, {}) else 0)
' "$cond" "$2"
}

fails=0
check() { # check <label> <got> <want>
  if [[ "$2" == "$3" ]]; then echo "ok: $1"; else echo "FAIL: $1 (got $2, want $3)"; fails=$((fails + 1)); fi
}

check "key unset: build-release is skipped" "$(runs build-release "")" 0
check "key unset: release-keys-notice runs" "$(runs release-keys-notice "")" 1
check "key set: build-release runs" "$(runs build-release x)" 1
check "key set: release-keys-notice is skipped" "$(runs release-keys-notice x)" 0

notice="$(yq -r '.jobs."release-keys-notice".steps[].run // ""' "$ci")"
if [[ "$notice" == *"::notice"* ]]; then echo "ok: the notice step prints ::notice"; else echo "FAIL: the notice step does not print ::notice"; fails=$((fails + 1)); fi

[[ "$fails" -eq 0 ]] || { echo "$fails check(s) failed" >&2; exit 1; }
echo "all release-keys gate checks passed"
