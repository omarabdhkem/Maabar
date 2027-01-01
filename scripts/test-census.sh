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
log=$(mktemp)
trap 'rm -f "$names" "$log"' EXIT
if ! cargo test --workspace -- --list > "$log" 2>&1; then
    printf 'cargo could not list the tests: this is a build problem, not a census\n' >&2
    cat "$log" >&2
    exit 1
fi
sed -n 's/: test$//p' "$log" | sort > "$names"

# An empty list is not a tree with no tests: it is the listing having gone wrong
# (a locked target directory, a filtered invocation). Reported as a diff against
# the census it would read as every test having been deleted at once.
if [ ! -s "$names" ]; then
    printf 'cargo listed no tests at all: nothing was compared\n' >&2
    cat "$log" >&2
    exit 1
fi

# The listing is a population selected by rule, so it can be smaller than the
# tree: a test in a target Cargo skips (unmet `required-features`), or one a
# filter hides, is in neither the listing nor the census, and the diff stays
# green while the suite shrinks. The tree is therefore counted directly.
declared=$(grep -rhE '^[[:space:]]*#\[test\]' --include='*.rs' \
    --exclude-dir=target --exclude-dir=.git . 2>/dev/null | wc -l | tr -d ' ')
listed=$(wc -l < "$names" | tr -d ' ')
if [ "$declared" -ne "$listed" ]; then
    printf 'the tree declares %s #[test](s) and cargo listed %s:\n\n' \
        "$declared" "$listed" >&2
    printf 'A test the listing does not carry is one the census cannot count, so\n' >&2
    printf 'this is a listing problem before it is a census problem. Check for a\n' >&2
    printf 'test target skipped for unmet required-features, then for a filter.\n' >&2
    exit 1
fi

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
