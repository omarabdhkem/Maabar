//! Guest fixture 13: an instruction the engine does not decode.
//!
//! It used to be `ADR`, which the engine decodes as of Barzek `faee369`. The
//! fixture now carries a SIMD load, which is still outside both backends and is
//! not something a batch of integer work is likely to bring in. What the fixture
//! is for is the refusal report, not the instruction: the report has to name the
//! body, the word and the guest address even though the engine says none of that.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  ldr q0, [x0]",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
