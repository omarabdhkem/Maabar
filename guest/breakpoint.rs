//! Guest fixture 11: a breakpoint.
//!
//! `_start` executes `brk #7`. The engine gives it its own fault code and hands
//! back the immediate, so the emulator can report it as a breakpoint rather
//! than as a supervisor call or a memory fault.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  brk #7",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
