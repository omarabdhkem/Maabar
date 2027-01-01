//! Guest fixture 48: a descriptor the process already had.
//!
//! `read(3, buffer, 64)` and then either the bytes on standard output (exit 0) or
//! exit 7 when there is nothing to read, which is what a closed descriptor answers.
//! It is the second image in an exec test: a descriptor that survives the exec reads,
//! and one marked `O_CLOEXEC` does not.
//!
//! Exit status: 0 when it read and wrote, 7 when the read was refused or empty.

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
    "  mov x0, #3",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #64",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le closed",
    "  mov x2, x0",
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x0, #0",
    "  b done",
    "closed:",
    "  mov x0, #7",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 64",
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
