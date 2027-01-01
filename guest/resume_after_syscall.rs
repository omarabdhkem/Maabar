//! Guest fixture 26: a supervisor call inside a function that returns afterwards.
//!
//! This is the shape of every libc wrapper that calls a syscall and returns, and
//! it is the one path a resume has to get right. `_start` calls two functions,
//! each writes a line and returns; the second call is reached only if the first
//! return went where the guest put it.
//!
//! An emulator that resumes by calling the engine afresh loses the return address
//! on the way back in - the engine zeroes `X30` to mark a chain root - so the
//! `ret` after the write goes to zero and the run ends silently with one line
//! written and no exit status.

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
    "  bl one",
    "  bl two",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    ".size _start, . - _start",
    ".global one",
    ".type one, %function",
    "one:",
    "  mov x0, #1",
    "  adrp x1, first",
    "  add x1, x1, :lo12:first",
    "  mov x2, #2",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  ret",
    ".size one, . - one",
    ".global two",
    ".type two, %function",
    "two:",
    "  mov x0, #1",
    "  adrp x1, second",
    "  add x1, x1, :lo12:second",
    "  mov x2, #2",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  ret",
    ".size two, . - two",
    ".section .rodata",
    "first:",
    ".ascii \"A\\n\"",
    "second:",
    ".ascii \"B\\n\"",
    nr_exit = const abi::syscall::SYS_EXIT,
    nr_write = const abi::syscall::SYS_WRITE,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
