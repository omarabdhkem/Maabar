//! Guest fixture 16: a write the emulator refuses, and the value it hands back.
//!
//! `_start` writes to descriptor 9, which the process does not have, and then
//! exits with whatever the call returned in `X0`. That is the second half of
//! what a returning call has to do: the guest has to see the answer, so the
//! status is the low byte of `-EBADF` rather than zero.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov x8, #64",
    "  mov x0, #9",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #6",
    "  svc #0",
    "  mov x8, #93",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "message:",
    "  .ascii \"hello\\n\"",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
