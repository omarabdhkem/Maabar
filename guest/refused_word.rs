//! Guest fixture 13: an instruction the engine does not decode.
//!
//! It used to be `ADR`, which the engine decodes as of Barzek `faee369`, and then
//! a SIMD load, which the engine decodes as of `224386e`. What the fixture is for
//! is the refusal report, not the instruction.
//!
//! Then it was `UDF #0`, chosen because it is the permanently undefined encoding
//! and "no batch of decoding will ever make it valid". That sentence was true of
//! the encoding and false of the engine: the exception work made `UDF` decode as a
//! trap, so the engine stopped refusing the word, the test that wanted a refusal
//! was ignored, and the reason written here went on reading as if it still held.
//! A fixture whose comment outlives its premise is how the next person reuses it.
//!
//! So the word is `RET X1` (`0xd65f0020`): this engine lowers only the static
//! return, `ret` with `Rn` = 30, and refuses any other register. That is a design
//! refusal rather than a gap - there is no batch of decoding that makes a return
//! through `x1` something this engine means to support - which is what the fixture
//! needs. `0xd65f0010` (`ret x16`) and `0x9b417c00` (`smulh`) are refused the same
//! way if a second is ever wanted.
//!
//! The report still has to name the body, the word and the guest address even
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
    "  .inst 0xd65f0020",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
