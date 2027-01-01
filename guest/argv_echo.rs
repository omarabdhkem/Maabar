//! Guest fixture 45: the words a process was started with.
//!
//! `SP` points at `argc`, and `argv[1]` is the second word of the array. This
//! fixture writes that word to standard output and exits with `argc`, so a test can
//! read both halves of the argument block back out of a run: the word the caller
//! passed, and how many of them there were.
//!
//! Exit status: the argument count.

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
    "  mov x19, sp",
    "  ldr x20, [x19]", // argc
    "  ldr x1, [x19, #16]", // argv[1]
    "  mov x2, #0",
    "length:",
    "  ldrb w3, [x1, x2]",
    "  cbz w3, write",
    "  add x2, x2, #1",
    "  b length",
    "write:",
    "  mov x0, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x0, x20",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
