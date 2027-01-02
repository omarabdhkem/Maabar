//! Guest fixture: a loop that never ends, in guest code.
//!
//! `_start` asks for the process id and branches back to itself, for ever. Nothing exits
//! and nothing prints. It exists so the wall-clock bound has something that genuinely runs
//! past it - a bound proven only by a deadline that has already passed has never stopped a
//! run.
//!
//! The supervisor call is what makes the loop visible to the bound: the bound is checked
//! between entries, and a bare `b _start` stays inside one translated block until the
//! engine's own step budget ends it. A turn through `svc` comes back to the emulator every
//! time, which is exactly the shape a hung guest has - work that keeps returning, and never
//! finishes.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov x8, #172", // getpid
    "  svc #0",
    "  b _start",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
