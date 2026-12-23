#!/usr/bin/env bash
# Fails if ed25519-dalek, blake2 or ml-dsa is reachable from a shipping build,
# or if a shipping member enables the test-seam feature of any crate.
#
# usher-testkit carries these crates for its test signers (ml-dsa for the
# ML-DSA-87 signer of I-1273), and usher-probes reaches them through it. Every
# other workspace member, found from `cargo metadata` so a new crate is covered
# without an edit, must show none of them in `cargo tree -e normal,build`. The
# same members must not turn on `test-seam`, by a normal dependency or by a feature of their own: the tree is
# read with all features and without dev-dependencies, and only the declaring
# crate's own line (the first line of its own tree) is exempt. A manifest scan,
# read from `cargo metadata` over every package, usher-testkit included, adds
# the rule that test-seam is turned on only from [dev-dependencies]: any other
# dependency kind, or a feature of the package's own that names it, is refused.
# An empty member list or a tree that does not name its member also fails: a
# check that saw nothing must not pass.
#
# usage: scripts/guard-signer-crates.sh [workspace-dir]
# GUARD_CARGO names the cargo to run (default: cargo); the fixture test uses it
# to feed the guard a tree that does not name its member.
set -euo pipefail

cargo_bin="${GUARD_CARGO:-cargo}"

cd "${1:-.}"

# The two test-only members. usher-testkit carries the signing crates for its
# test signer, and usher-probes takes the testkit as a normal dependency, so it
# reaches them through it. Nothing else is exempt, and the list is not derived
# from `publish`, which the workspace sets for every crate. A shipping member
# that depended on either would reach the signing crates and fail here.
exempt=(usher-testkit usher-probes)

names="$("$cargo_bin" metadata --no-deps --format-version 1 | jq -r '.packages[].name')"
members="$(printf '%s\n' "$names" | grep -vxF -f <(printf '%s\n' "${exempt[@]}") || true)"
if [[ -z "$members" ]]; then
  echo "guard: no workspace member other than ${exempt[*]} was found" >&2
  exit 1
fi

status=0
metadata="$("$cargo_bin" metadata --no-deps --format-version 1)"
# The test-seam manifest scan reads every package, usher-testkit included: its
# exemption is for the signing crates only.
while IFS= read -r package; do
  # kind is null for a normal dependency, "build" or "dev". A target-specific
  # table shows as its own entry with the same kind.
  # A jq error must fail the guard: tested in an `if` condition it would read as
  # "no hit", so the call is made on its own and its status checked.
  if ! hits="$(printf '%s\n' "$metadata" | jq -r --arg m "$package" '
      .packages[] | select(.name == $m) |
      ( .dependencies[] | select(.kind != "dev" and (.features | index("test-seam"))) | "dependency " + .name ),
      ( .features | to_entries[] | select(.value | map(test("(^|/)test-seam$")) | any) | "feature " + .key )')"; then
    echo "guard: jq failed reading the test-seam declarations of ${package}" >&2
    status=1
    continue
  fi
  if [[ -n "$hits" ]]; then
    echo "guard: ${package} declares test-seam outside [dev-dependencies]:" >&2
    printf '%s\n' "$hits" >&2
    status=1
  fi
done <<< "$names"
while IFS= read -r member; do
  tree="$("$cargo_bin" tree --locked -e normal,build --target all --all-features -p "$member" --prefix none)"
  if ! printf '%s\n' "$tree" | grep -q "^${member} "; then
    echo "guard: cargo tree did not list ${member}" >&2
    status=1
    continue
  fi
  if hits="$(printf '%s\n' "$tree" | grep -E '^(ed25519-dalek|blake2|ml-dsa) v')"; then
    echo "guard: ${member} reaches a test-only signing crate:" >&2
    printf '%s\n' "$hits" >&2
    status=1
  fi
  features="$("$cargo_bin" tree --locked -e normal,build --target all --all-features -p "$member" --prefix none -f '{p} {f}')"
  if hits="$(printf '%s\n' "$features" | grep -v "^${member} v" | grep -E ' ([^ ]*,)?test-seam(,[^ ]*)?$' || true)" && [[ -n "$hits" ]]; then
    echo "guard: ${member} enables test-seam:" >&2
    printf '%s\n' "$hits" >&2
    status=1
  fi
done <<< "$members"
exit "$status"
