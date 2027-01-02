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
//! Then it was `RET X1` (`0xd65f0020`), on the argument that lowering only the
//! static return is a design refusal and not a gap. That argument was wrong the
//! same way `UDF` was: on 2 January the engine took `RET Xn` for every register but
//! `X30`, the word stopped being refused, and this fixture's premise closed under
//! it for the third time. A refusal that rests on what the engine does not do yet
//! is a gap with a longer fuse.
//!
//! So the word is `0xd65f0010`, and the reason is not about this engine at all:
//! `RET Xn` is `0xd65f0000 | (n << 5)` with bits 4..0 fixed at zero, so `0x10`
//! sets bit 4 inside a field the architecture requires to be zero. The encoding is
//! unallocated - it is not `ret x16`, which is what the previous version of this
//! comment called it - and no decode can ever make it legal, because making it
//! legal would be redefining the instruction set.
//!
//! The rule the three rewrites teach: **a refusal fixture uses an unallocated
//! encoding, never an unimplemented one.** `0x9b417c00` (`smulh`) is refused today
//! and is the wrong kind of word for exactly that reason.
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
    "  .inst 0xd65f0010",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
