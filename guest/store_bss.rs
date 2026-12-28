//! Guest fixture 4: a store into zero-filled memory.
//!
//! `SLOT` lives in `.bss`: the image declares 32 bytes of it and supplies none,
//! so the loader has to zero-fill. `_start` takes the address in `X0`, reads the
//! value before writing it (which must be zero), stores `55`, reads it back, and
//! returns their sum, so the value is 55 only if the zero fill was mapped and
//! the store landed.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  ldr x2, [x0]",
    "  mov x1, #55",
    "  str x1, [x0]",
    "  ldr x3, [x0]",
    "  add x0, x2, x3",
    "  ret",
    ".size _start, . - _start",
    ".bss",
    ".p2align 3",
    ".global slot",
    ".type slot, %object",
    "slot:",
    "  .skip 32",
    ".size slot, . - slot",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
