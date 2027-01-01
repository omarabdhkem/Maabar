//! Guest fixture: an instruction the engine does not decode.
//!
//! `.inst 0xd8000000` is a word outside the instruction subset the engine
//! lowers, so both backends refuse the body rather than run it. The emulator's
//! refusal report is tested on this: the report has to name the body, the word
//! and the guest address even though the engine's own error carries none of
//! that.
//!
//! The word is not the point of the fixture. Which words the engine refuses
//! changes with every engine release, so a test that hard-codes one is a test
//! that expires; this one names the word it actually found in the image.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  .inst 0xd8000000",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
