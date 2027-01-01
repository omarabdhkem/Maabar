//! Guest fixture: a wait with nothing to wait for.
//!
//! `wait4(2, &status, 0, 0)` from a process whose children are a pid that is not one of its own.
//! The answer has to be `ECHILD` (-10) and the guest carries on: a program that waits
//! and is told there is nothing to wait for can act on that, where a stop would leave
//! it with nothing.
//!
//! Exit status: 0 when the answer was ECHILD, 5 when it was anything else.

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
    "  mov x0, #2",
    "  adrp x1, status",
    "  add x1, x1, :lo12:status",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_wait4}",
    "  svc #0",
    "  cmn x0, #10",
    "  b.ne wrong",
    "  mov x0, #0",
    "  b done",
    "wrong:",
    "  mov x0, #5",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    ".section .data",
    ".p2align 3",
    "status:",
    ".zero 4",
    nr_wait4 = const abi::syscall::SYS_WAIT4,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
