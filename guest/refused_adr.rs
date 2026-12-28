//! Guest fixture 13: an instruction the engine does not decode.
//!
//! `adr x1, .` is `ADR`, which the decoder does not accept while it does accept
//! `ADRP`. Both backends refuse it, so this is the fixture the emulator's
//! refusal report is tested on: the report has to name the body, the word and
//! the guest address even though the engine says none of that.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  adr x1, .",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
