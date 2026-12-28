//! Guest fixture 14: a call through a slot, the shape a PLT stub has.
//!
//! `_start` computes the address of a slot with `adrp` and `add`, loads the
//! address it holds, and calls through it, which is how a real image calls a
//! function it does not name at link time. The engine resolves that call only
//! when the loader binds the slot in the code map, so this fixture is the one
//! that shows a slot the loader filled: without it the call is refused by name
//! ("the loader did not bind it"), with it the call runs.
//!
//! The image is linked with `--no-relax` so the `adrp`/`add` pair survives:
//! without it `lld` turns the pair into `nop`/`adr`, and `ADR` is not decoded.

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
    "  adrp x16, slot",
    "  add x16, x16, :lo12:slot",
    "  ldr x17, [x16]",
    "  blr x17",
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
    ".data",
    ".p2align 3",
    ".global slot",
    ".type slot, %object",
    "slot:",
    "  .quad 0",
    ".size slot, . - slot",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
