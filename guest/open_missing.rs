//! Guest fixture: a failing syscall, its errno, and what the guest does with it.
//!
//! `openat` of a path that is not there, then a branch on the errno the emulator
//! returned. The message the guest writes depends on that branch, so a run that
//! prints `enoent` has carried the errno from the syscall through a comparison
//! into the bytes on descriptor 2 - which no fixture did before: every other
//! stderr assertion here is a fixed string a fixture wrote, and every errno
//! assertion is a scalar the test read back.
//!
//! Exit status: 3 when the open answered `ENOENT`, 4 when it answered any other
//! error, 5 when it unexpectedly succeeded. The three are distinct so a test can
//! tell "the right errno reached the guest" from "some error did".

#![no_std]
#![no_main]

use core::arch::global_asm;

// The guest's syscall numbers, from the fixture tree's one header.
#[allow(dead_code)]
mod abi {
    include!("abi.rs");
}

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    // openat(AT_FDCWD, "/nope", O_RDONLY, 0) - a path that is not under the root.
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.ge opened",
    // ENOENT is -2. The branch is the whole point: the status and the bytes both
    // depend on the value the syscall returned, not on the fact that it failed.
    "  cmp x0, #-2",
    "  b.eq enoent",
    "  mov x19, #4",
    "  adrp x20, other",
    "  add x20, x20, :lo12:other",
    "  mov x21, #6",
    "  b emit",
    "enoent:",
    "  mov x19, #3",
    "  adrp x20, missing",
    "  add x20, x20, :lo12:missing",
    "  mov x21, #7",
    "  b emit",
    "opened:",
    "  mov x19, #5",
    "  b done",
    "emit:",
    // write(2, message, length)
    "  mov x0, #2",
    "  mov x1, x20",
    "  mov x2, x21",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "done:",
    "  mov x0, x19",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"/nope\"",
    "missing:",
    ".ascii \"enoent\\n\"",
    "other:",
    ".ascii \"other\\n\"",
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
