#!/usr/bin/env bash
#
# One command that answers whether this repository is sound, cheapest check
# first, stopping at the first failure. The three gate lines in
# `crates/maabar-tests` are inside `cargo test`, so this is the whole gate and
# not a subset of it.
#
# The guest fixtures are built by the tests themselves, which needs `rustc` with
# the `aarch64-unknown-none` target: `rustup target add aarch64-unknown-none`.
# Without it the tests fail on `guest fixture build failed`, which is a toolchain
# problem rather than a repository problem and is said so here rather than
# discovered by whoever runs it next.
#
# Usage: scripts/check.sh [--fast]   (--fast skips the release-profile run)
set -euo pipefail

fast=0
mode=full
case "${1:-}" in
    "") ;;
    --fast) fast=1 ;;
    --identity) mode=identity ;;
    *)
        echo "usage: $0 [--fast|--identity]" >&2
        exit 2
        ;;
esac

# A push reports an all-zero base, and a base of all zeros is not a commit: the
# check would try to resolve it and refuse for the wrong reason. The workflow
# used to strip it in a `case` of its own; it lives here now, so the one
# definition of the step is this file.
case "${COMMIT_IDENTITY_BASE:-}" in
    ''|0000000000000000000000000000000000000000) unset COMMIT_IDENTITY_BASE || true ;;
esac

step() {
    printf '\n== %s\n' "$1"
}

step "commit identity"
# First, before anything slower: a commit that counts for nobody is a worse
# failure than a test that fails, because the build goes green either way.
python3 scripts/check-commit-identity.py

step "commit identity: the check itself refuses a stranger and reports an empty range"
# The check passes on an empty range, and an empty range is what a caller gets by
# accident when the base resolves to HEAD. So the check is tested rather than
# trusted: three throwaway repositories, a stranger's commit, the owner's, and an
# empty range.
python3 scripts/test-check-commit-identity.py

if [ "$mode" = identity ]; then
    exit 0
fi

step "format"
cargo fmt --all -- --check

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "census"
# The census is a measurement, not a build: it walks the corpus and prints what
# the translator refused. Kept from the branch's own gate rather than dropped in
# the merge, because a count nothing compares is not a guard.
sh scripts/test-census.sh

step "doc counts"
# The numbers the page states are claims about this tree, and nothing read them
# before this step: the census was compared with the tree, and the page with
# nothing. Needs no compiler, so it runs before the build.
python3 scripts/check-doc-counts.py

step "guest fixtures"
# The tests read generated aarch64 ELFs from guest/bin, and that directory is
# not committed. Building them here is what makes a fresh clone green without
# anyone remembering to run this first - the failure it prevents is a test that
# reports a missing fixture and looks like a broken test.
sh scripts/build-guest.sh

step "tests"
cargo test --workspace --locked

if [ "$fast" -eq 0 ]; then
    # The release profile carries overflow-checks = true on purpose, set in the
    # workspace Cargo.toml. Do not turn it off for speed: a release run that
    # cannot panic the way debug does is a green run that measured less than it
    # claims.
    step "tests, release profile"
    cargo test --workspace --locked --release
fi

printf '\nall checks passed\n'
