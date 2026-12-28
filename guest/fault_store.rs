//! Guest fixture 6: one store, at whatever address the loader is told to use.
//!
//! `_start` takes the address in `X0` and stores `40` through it. Pointed at the
//! guard page below the stack the store faults, which is what the emulator's
//! fault report is tested on; pointed inside the stack it does not, which keeps
//! the fault from being an artifact of the fixture.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov x1, #40",
    "  str x1, [x0]",
    "  mov x0, #0",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
