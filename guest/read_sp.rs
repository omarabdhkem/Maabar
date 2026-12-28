//! Guest fixture 20: the argument block at the entry stack pointer.
//!
//! `_start` loads `argc` from `[sp]` and `argv[0]` from `[sp, #8]`, which is what
//! a real `_start` does before anything else. Every other fixture writes below
//! `SP` with a pre-index store and never touches `[sp]` itself, which is how a
//! stack pointer pointing at an unmapped address went unnoticed.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  ldr x0, [sp]",
    "  ldr x1, [sp, #8]",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
