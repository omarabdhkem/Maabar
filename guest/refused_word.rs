//! Guest fixture 13: an instruction the engine does not decode.
//!
//! It used to be `ADR`, which the engine decodes as of Barzek `faee369`, and then
//! a SIMD load, which the engine decodes as of `224386e`. What the fixture is for
//! is the refusal report, not the instruction, so it now carries `UDF #0`, the
//! permanently undefined encoding: no batch of decoding will ever make it valid,
//! and the report still has to name the body, the word and the guest address even
//! though the engine says none of that.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  .inst 0x00000000",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
