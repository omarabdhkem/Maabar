//! Guest fixture 10: a call the emulator has no answer for.
//!
//! `_start` asks for `futex` (call 98), which the table does not hold, so the
//! emulator refuses by number instead of guessing what the guest meant or where
//! it would continue.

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
    "  mov x8, #{nr_futex}",
    "  mov x0, #0",
    "  mov x1, #0",
    "  mov x2, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    nr_futex = const abi::syscall::SYS_FUTEX,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
