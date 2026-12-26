//! Guest fixture 2: the same sum, reached through an indirect call.
//!
//! `_start` calls through `X2`, which the emulator fills with the address of
//! `accumulate` from the image's own symbol table. That is the shape a loader
//! gives a guest: a resolved address in a register, not a static branch. The
//! translator cannot lower `blr`, because a register target is not a static
//! branch, so this fixture is the refusal the milestone's second half needs.
//!
//! `accumulate` ends by returning to the host rather than to its caller, and
//! that is deliberate. At the pinned engine commit an indirect call's return
//! address is not a registered unit return address, so a `ret` back to the
//! instruction after the `blr` is rejected. `docs/ENGINE-FINDINGS.md` records
//! the gap; when the engine lands dispatch this fixture goes back to a plain
//! `ret` and the assertion on the value stays the same.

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
    "  mov x4, #10",
    "  blr x2",
    "  mov x30, x9",
    "  ret",
    ".size _start, . - _start",
    ".global accumulate",
    ".type accumulate, %function",
    "accumulate:",
    "  add x0, x0, x1",
    "  add x1, x1, #1",
    "  cmp x1, x4",
    "  b.le accumulate",
    "  mov x30, #0",
    "  ret",
    ".size accumulate, . - accumulate",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
