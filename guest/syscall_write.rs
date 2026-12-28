//! Guest fixture 10: a call the emulator cannot answer yet.
//!
//! `_start` asks for `write` (call 64) with a null buffer, which the emulator
//! refuses by number: answering it would mean resuming the guest after the
//! `svc`, and the engine does not report where the instruction was. The test
//! asserts the refusal names the number and the body.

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
    "  mov x0, #1",
    "  mov x1, #0",
    "  mov x2, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
