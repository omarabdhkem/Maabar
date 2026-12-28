//! Guest fixture 5: the guest stack.
//!
//! `_start` moves `SP` down one 16-byte slot, stores `40` through it, loads it
//! back, restores `SP`, and returns the value plus 15. It returns 55 only if the
//! stack region the engine allocated is mapped and reachable at the pointer the
//! emulator handed the guest.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  sub sp, sp, #16",
    "  mov x1, #40",
    "  str x1, [sp]",
    "  ldr x2, [sp]",
    "  add sp, sp, #16",
    "  add x0, x2, #15",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
