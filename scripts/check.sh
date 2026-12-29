#!/bin/sh
# The gate, in one place, stopping at the first thing that fails.
#
# Every check this repository asks for is here, in the order that finds the
# cheapest failure first, and each one's own exit status is the script's: nothing
# is piped, because a pipeline reports the status of its last command and a gate
# that reports the wrong status is a gate that hides a failure.
#
# Usage:
#   scripts/check.sh                 the whole gate
#   scripts/check.sh fmt clippy      only the steps named
#
# The steps are fmt, clippy, census, tests. `tests` needs the real image and the
# kernel, through MAABAR_IMAGE and MAABAR_QEMU, the same way `cargo test` does; the
# golden tests say what they are missing if they are not set.
set -eu
root=$(dirname "$0")/..
cd "$root"
PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export PATH

step_fmt() { cargo fmt --all --check; }
step_clippy() { cargo clippy --workspace --all-targets -- -D warnings; }
step_census() { sh scripts/test-census.sh; }
step_tests() { cargo test --workspace; }

if [ "$#" -eq 0 ]; then
    set -- fmt clippy census tests
fi

for step in "$@"; do
    case "$step" in
        fmt | clippy | census | tests) ;;
        *)
            printf 'no such step: %s (fmt, clippy, census, tests)\n' "$step" >&2
            exit 2
            ;;
    esac
    printf '== %s\n' "$step"
    "step_$step"
done
printf 'the gate passed: %s\n' "$*"
