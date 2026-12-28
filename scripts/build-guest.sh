#!/bin/sh
# Build the guest fixtures as freestanding AArch64 ELFs.
#
# No standard library, no C runtime, no system linker script: rustc's bundled
# lld links the image with -nostdlib and nothing else.
set -eu

target=aarch64-unknown-none
out=${1:-guest/bin}
mkdir -p "$out"

for name in sum_bl sum_blr store_data store_bss spill_stack fault_store tls_read thread_pointer exit_status syscall_write breakpoint halt refused_adr; do
    extra=""
    case "$name" in
        # The fixtures with a section nothing in .text references keep it by
        # asking lld not to garbage-collect sections. rustc passes
        # --gc-sections by default, so without this the linker drops the
        # section and the fixture has no data segment to store into, or no
        # thread-local storage to initialise.
        store_data|store_bss|tls_read|thread_pointer) extra="-C link-arg=--no-gc-sections" ;;
    esac
    rustc \
        --target "$target" \
        -C panic=abort \
        -C linker=rust-lld \
        -C link-arg=-nostdlib \
        $extra \
        -C opt-level=2 \
        -C debuginfo=0 \
        "guest/$name.rs" \
        -o "$out/$name.elf"
    printf '%s\n' "$out/$name.elf"
done
