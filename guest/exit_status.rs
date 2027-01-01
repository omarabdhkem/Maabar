//! Guest fixture 9: a program that ends itself.
//!
//! `_start` asks for `exit` (AArch64 Linux call 93) with status 42. The engine
//! surfaces the supervisor call and answers nothing; what the call means is the
//! emulator's decision, and the emulator ends the run with that status.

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
    "  mov x8, #{nr_exit}",
    "  mov x0, #42",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
