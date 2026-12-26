#!/bin/sh
# Build the two guest fixtures as freestanding AArch64 ELFs.
#
# No standard library, no C runtime, no system linker script: rustc's bundled
# lld links the image with -nostdlib and nothing else.
set -eu

target=aarch64-unknown-none
out=${1:-guest/bin}
mkdir -p "$out"

for name in sum_bl sum_blr; do
    rustc \
        --target "$target" \
        -C panic=abort \
        -C linker=rust-lld \
        -C link-arg=-nostdlib \
        -C opt-level=2 \
        -C debuginfo=0 \
        "guest/$name.rs" \
        -o "$out/$name.elf"
    printf '%s\n' "$out/$name.elf"
done
