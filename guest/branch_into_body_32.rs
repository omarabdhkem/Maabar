//! Guest fixture 332: a compare-branch whose target is inside another body.
//!
//! `cbnz w0` jumps over a supervisor call and lands four bytes past the start of
//! the body on the other side, so the target is a real instruction that no body
//! begins at. That is the shape a compiler produces whenever a conditional branch
//! spans a syscall, and it is the one the engine's unit closure has to carry.
//!
//! It does not run yet, and the two widths fail differently, which is the point of
//! having both:
//!
//! - the 32-bit form is refused with `branch target address ... was not emitted`,
//!   the error the single-body fallback produces when the closure was not carried;
//! - the 64-bit form runs and then stops with a guest fault, because the branch
//!   left through the dispatcher and the dispatcher refuses a mid-body entry.
//!
//! A run that exits 5 has taken the branch and reached its target.

#![no_std]
#![no_main]

use core::arch::global_asm;

// The guest's syscall numbers, from the fixture tree's one header.
#[allow(dead_code)]
mod abi {
    include!("abi.rs");
}

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov w0, #1",
    "  cbnz w0, over",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    "  mov x0, #0",
    "over:",
    "  mov x0, #5",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
