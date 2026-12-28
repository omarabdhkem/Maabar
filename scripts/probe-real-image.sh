#!/bin/sh
# Run a real static image through the emulator and say where it stops.
#
# The image is not in this repository because it is five megabytes of somebody
# else's libc. Build one with:
#
#   rustup target add aarch64-unknown-linux-musl
#   printf 'fn main(){println!("hello from aarch64");}\n' > hello.rs
#   rustc --target aarch64-unknown-linux-musl -C target-feature=+crt-static \
#         -C linker=rust-lld -C link-arg=-static hello.rs -o hello_aarch64
#
# Then: scripts/probe-real-image.sh /path/to/hello_aarch64
#
# It prints the census of words the engine refuses, and then where the run stops.
# One command, so that when the engine lands a batch the answer is one line away.
set -eu
image=${1:-/tmp/probe/hello_aarch64}
root=$(dirname "$0")/..
cd "$root"
cargo build --quiet
echo "== census"
./target/debug/maabar-census "$image" | tee /tmp/census.txt | sed -n '1,11p'
echo
echo "== run"
# The run stops with a non-zero status whenever the engine refuses a word, which is
# the normal outcome here, so the status is captured rather than left to set -e.
set +e
./target/debug/maabar "$image" > /tmp/probe-run.txt 2>&1
status=$?
set -e
tail -4 /tmp/probe-run.txt
echo "   [exit $status]"
