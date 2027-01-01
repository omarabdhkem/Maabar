//! Guest fixture 17: two calls that return, one after the other.
//!
//! The second call is the interesting one: the emulator re-enters the engine at
//! the instruction after the first, so locating the second call cannot be done by
//! replaying the run from the image's entry point. If it were, the replay would
//! find the first call and the second write would go to the wrong descriptor.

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
    "  adrp x1, first",
    "  add x1, x1, :lo12:first",
    "  mov x2, #2",
    "  svc #0",
    "  mov x8, #{nr_write}",
    "  mov x0, #2",
    "  adrp x1, second",
    "  add x1, x1, :lo12:second",
    "  mov x2, #2",
    "  svc #0",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "first:",
    "  .ascii \"ab\"",
    "second:",
    "  .ascii \"cd\"",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
