//! Guest fixture: a write that succeeds, and then a call the table does not hold.
//!
//! `_start` writes `hello\n` to descriptor 1, then asks for `futex` (call 98),
//! which the table does not hold. The run therefore ends on an error rather than
//! on a report, and the bytes the guest wrote before that stop have to survive
//! it: a stop that drops them reports a program that printed as one that did
//! not.
//!
//! The image is linked with `--no-relax` so the `adrp`/`add` pair that computes
//! the buffer address survives, and with `--no-gc-sections` so the message
//! section is kept.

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
    "  mov x8, #{nr_write}",
    "  mov x0, #1",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #6",
    "  svc #0",
    "  mov x8, #{nr_futex}",
    "  mov x0, #0",
    "  mov x1, #0",
    "  mov x2, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "message:",
    "  .ascii \"hello\\n\"",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_futex = const abi::syscall::SYS_FUTEX,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
