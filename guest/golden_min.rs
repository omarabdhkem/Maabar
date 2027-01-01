//! A minimal image for the golden gate: a write from a static buffer, then exit 0.
//!
//! It is deliberately the opposite of the real image in every way that matters
//! to the gate - no libc, no heap, no dynamic anything, one `write` of a fixed
//! string out of `.rodata` and one `exit`. Where the real image is 5.1 MB and
//! only present where someone put it, this one is a few hundred bytes and lives
//! in the repository, so the golden comparison runs everywhere rather than only
//! where the big binary happens to be.
//!
//! `clz` and `rev` sit in the path on purpose: they are the data-processing
//! (1 source) group that was missing from the decoder until tonight, so this
//! image is also a regression test for the group rather than only a second data
//! point. Neither result reaches the write - they are computed into registers the
//! write does not use - so the output stays a fixed six bytes whatever they do,
//! and the golden record is what would catch them going wrong.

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
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x0, #1",
    "  mov x2, #6",
    "  clz w3, w2",
    "  rev w4, w3",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "message:",
    "  .ascii \"hello\\n\"",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
