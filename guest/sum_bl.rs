//! Guest fixture 1: a freestanding AArch64 program whose entry calls a second
//! function directly.
//!
//! Built with `-nostdlib`, no standard library and no C runtime: the only thing
//! in the image is the two functions below. `_start` sums 1..=10 by calling
//! `accumulate` with `bl`, so the value the host compares against is 55.
//!
//! AArch64 code that calls must preserve `X30`, because `bl` overwrites it;
//! `_start` keeps its own link register in `X9` across the call.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov x9, x30",
    "  mov x0, #0",
    "  mov x1, #1",
    "  mov x2, #10",
    "  bl accumulate",
    "  mov x30, x9",
    "  ret",
    ".size _start, . - _start",
    ".global accumulate",
    ".type accumulate, %function",
    "accumulate:",
    "  add x0, x0, x1",
    "  add x1, x1, #1",
    "  cmp x1, x2",
    "  b.le accumulate",
    "  ret",
    ".size accumulate, . - accumulate",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
