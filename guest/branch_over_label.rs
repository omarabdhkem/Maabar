//! Guest fixture 25: a conditional branch that jumps over a local label.
//!
//! `lld` emits a symbol for every label in an assembly body, so a loader that
//! ends a body at the next symbol cuts this function in half at `taken` and
//! `not_below`. The branch then names an address no body of its own holds, and
//! the engine refuses it before a single instruction runs.
//!
//! The exit status is 9 only when both branches did the right thing: the `b.eq`
//! was taken, so the 7 was skipped, and the `b.lo` was not, because 1 is not
//! below 0, so the 8 was added.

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
    "  mov x0, #0",
    "  cmp x0, #0",
    "  b.eq taken",
    "  mov x0, #7",
    "taken:",
    "  mov x1, #1",
    "  cmp x1, #0",
    "  b.lo not_below",
    "  add x0, x0, #8",
    "not_below:",
    "  add x0, x0, #1",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
