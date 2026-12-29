#!/bin/sh
# Compare the tests in the tree with the census of them.
#
# The census is a list of test names, one per line, and this script fails when the
# tree and the list disagree. Its job is a deletion: a change that removes a test
# has to remove its line here too, so the removal is two visible lines in a diff
# rather than a suite that is quietly four tests smaller and still green. That has
# happened in this repository - a block replacement took four tests with it and
# `cargo test` stayed green - and a count nobody compares is not a guard.
#
# Usage:
#   scripts/test-census.sh           check, and exit 1 when the tree and the list differ
#   scripts/test-census.sh --update  rewrite the census from the tree
#
# The names come from cargo's own list, not from a pattern over the source, so a
# test that is compiled out, filtered or renamed shows up as what it is.
set -eu
root=$(dirname "$0")/..
cd "$root"
census=crates/maabar-tests/census.txt

names=$(mktemp)
trap 'rm -f "$names"' EXIT
cargo test --workspace -- --list 2>/dev/null \
    | sed -n 's/: test$//p' \
    | sort > "$names"

if [ "${1:-}" = "--update" ]; then
    cp "$names" "$census"
    printf 'wrote %s: %s test(s)\n' "$census" "$(wc -l < "$census" | tr -d ' ')"
    exit 0
fi

if [ ! -f "$census" ]; then
    printf '%s is missing: run scripts/test-census.sh --update and commit it\n' "$census" >&2
    exit 1
fi

if diff -u "$census" "$names" > /tmp/test-census.diff 2>&1; then
    printf '%s test(s), all in the census\n' "$(wc -l < "$names" | tr -d ' ')"
    exit 0
fi

printf 'the tests in the tree and the census disagree:\n\n' >&2
cat /tmp/test-census.diff >&2
printf '\nIf a test was removed on purpose, remove its line here in the same change and\n' >&2
printf 'say in the commit message which one went and why. If it was removed by\n' >&2
printf 'accident, this is the only thing that would have told you.\n' >&2
exit 1
