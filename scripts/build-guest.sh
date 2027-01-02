#!/bin/sh
# Build the guest fixtures as freestanding AArch64 ELFs.
#
# No standard library, no C runtime, no system linker script: rustc's bundled
# lld links the image with -nostdlib and nothing else.
set -eu

target=aarch64-unknown-none
out=${1:-guest/bin}
mkdir -p "$out"

# A fixture is rebuilt only when its source, or this script, is newer than the
# binary. The whole set is about a hundred seconds to build, which every test
# binary that touches a fixture pays on its first use - and a suite that rebuilds
# thirteen unchanged images to run one test is measuring the build, not the engine.
# The cache key is the source, the shared header, this script and the compiler. A
# toolchain that changes can change what a fixture's source produces - a codegen
# difference is exactly the kind of thing a stale binary would hide - so a different
# `rustc` throws the whole set away. A fixture is one file plus `guest/abi.rs`, the
# header that holds the guest's open-flag numbers, so a change to the header rebuilds
# every fixture rather than leaving the ones that include it at the old numbers; its
# link flags are in this script.
version=$(rustc --version 2>/dev/null || echo "no rustc")
stamp="$out/.rustc-version"
if [ ! -f "$stamp" ] || [ "$(cat "$stamp")" != "$version" ]; then
    rm -f "$out"/*.elf
    printf '%s\n' "$version" > "$stamp"
fi

stale() {
    [ -f "$out/$1.elf" ] || return 0
    [ "$out/$1.elf" -nt "guest/$1.rs" ] || return 0
    [ "$out/$1.elf" -nt "guest/abi.rs" ] || return 0
    [ "$out/$1.elf" -nt "$0" ] || return 0
    return 1
}

for name in sum_bl sum_blr store_data store_bss spill_stack fault_store tls_read thread_pointer exit_status syscall_unknown breakpoint halt refused_word plt_call write_hello write_bad_fd write_twice read_sp syscall_noops writev_regions auxv_walk branch_over_label resume_after_syscall syscalls_fd write_at_exit syscalls_meta syscalls_poll branch_into_body_32 branch_into_body_64 branch_after_branch refused_register write_then_unknown golden_min \
     prot_none_fault prot_none_round_trip file_read dir_walk file_lifecycle pipe_round_trip relative_paths list_after_write exec_second argv_echo read_relative exec_after_chdir read_fd3 exec_after_open_keep exec_after_open_cloexec fork_child fork_wait wait_no_child wait_other_pid socketpair_round_trip tcp_echo poll_then_read pipe_fork_flow fixed_addresses tls_from_tpidr open_missing clock_probe loop_forever; do
    if ! stale "$name"; then
        printf '%s\n' "$out/$name.elf"
        continue
    fi
    extra=""
    # A fixture linked where the image says it is: the same address busybox's first
    # PT_LOAD names, so the loader's fixed-address path is exercised by the suite
    # rather than only by a binary nobody can link here.
    if [ "$name" = fixed_addresses ]; then
        extra="-C link-arg=-Ttext=0x400000"
    fi
    case "$name" in
        # The fixtures with a section nothing in .text references keep it by
        # asking lld not to garbage-collect sections. rustc passes
        # --gc-sections by default, so without this the linker drops the
        # section and the fixture has no data segment to store into, or no
        # thread-local storage to initialise.
        store_data|store_bss|tls_read|thread_pointer|tls_from_tpidr) extra="-C link-arg=--no-gc-sections" ;;
        # The PLT-shaped fixture needs its adrp/add pair kept as a pair as well
        # as its slot kept: lld relaxes the pair into nop/adr when the target is
        # close, and ADR is not decoded, so the call would never reach the slot.
        plt_call) extra="-C link-arg=--no-gc-sections -C link-arg=--no-relax" ;;
        # The fixtures that write to a descriptor compute its address with
        # adrp/add, for the same reason: the pair has to survive relaxation.
        write_hello|write_bad_fd|write_twice|syscall_noops|golden_min|file_read|dir_walk|file_lifecycle|pipe_round_trip|relative_paths|list_after_write|exec_second|read_relative|exec_after_chdir|read_fd3|exec_after_open_keep|exec_after_open_cloexec|fork_child|fork_wait|wait_no_child|wait_other_pid|socketpair_round_trip|tcp_echo|poll_then_read|pipe_fork_flow|tls_from_tpidr|open_missing|clock_probe) extra="-C link-arg=--no-relax" ;;
        # The vector fixture keeps its .data section and its adrp/add pair.
        auxv_walk|branch_over_label) extra="-C link-arg=--no-relax" ;;
        write_at_exit|syscalls_fd|syscalls_meta|syscalls_poll|write_then_unknown) extra="-C link-arg=--no-gc-sections -C link-arg=--no-relax" ;;
        resume_after_syscall) extra="-C link-arg=--no-relax" ;;
        writev_regions) extra="-C link-arg=--no-gc-sections -C link-arg=--no-relax" ;;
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
