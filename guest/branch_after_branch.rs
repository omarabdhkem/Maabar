//! Guest fixture 365: a target reachable only through a branch from another body.
//!
//! The body that holds `over` starts before it, at `b skip`. `b` is unconditional,
//! so walking forward from the start of that body never reaches `over`; the only
//! way in is `cbz w0, over` from the body on the other side of the supervisor call.
//! The body boundary sits where the engine puts it, after the `svc`.
//!
//! That is the shape the closure has to carry and the one a body-wide block does
//! not: `over` is a leader (a branch names it) that reachability from the body's
//! first instruction does not arrive at. If the block start is only seeded at the
//! first instruction, `over` never becomes one and its address is never emitted.
//!
//! A run that exits 5 has taken the branch and reached its target. Exiting 0 means
//! the first body ran on to its own `svc`, which is what happens if the branch is
//! not taken; exiting 9 means control fell out of `over` into `skip`.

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
    "  mov w0, #0",
    "  cbz w0, over",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    "  b skip",
    "  mov x0, #7",
    "over:",
    "  mov x0, #5",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "skip:",
    "  mov x0, #9",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
