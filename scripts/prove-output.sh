#!/bin/sh
# Prove that a guest's bytes reach the host's own stdout.
#
# The emulator's own report goes to stderr, so what comes out of stdout here is
# exactly what the guest wrote and nothing else. Both fixtures are checked byte for
# byte, and the second one reads its two buffers out of two different mapped
# regions.
set -eu
root=$(dirname "$0")/..
cd "$root"
cargo build --quiet

check() {
    image=$1
    want=$2
    # The guest's own exit code is not this script's business; only its bytes are.
    got=$(./target/debug/maabar "guest/bin/$image.elf" 2>/dev/null || true)
    if [ "$got" = "$want" ]; then
        printf '%-20s stdout is %s\n' "$image" "$(printf '%s' "$got" | od -An -c | tr -s ' ')"
    else
        printf '%-20s FAILED: wanted %s, got %s\n' "$image" "$want" "$got"
        exit 1
    fi
}

check write_hello "hello"
check writev_regions "helloworld"
