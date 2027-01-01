//! Guest fixture 28: the bytes only come out at the end, through nested returns.
//!
//! The real image will not write when it first thinks of it: libc answers `ENOTTY`
//! to `isatty` on a pipe, so stdout is fully buffered and the bytes leave at the
//! exit flush, several frames deep, after everything else has run. This fixture is
//! that shape without a libc: `_start` calls three functions in turn, only the last
//! of which writes, and it reaches the write through two more calls of its own.
//!
//! So a run that prints `late` has unwound six calls, and a run that prints
//! nothing has not reached the end - which is exactly the distinction that matters
//! once the image starts buffering.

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
    "  bl setup",
    "  bl work",
    "  bl flush",
    "  mov x8, #{nr_exit_group}",
    "  mov x0, #0",
    "  svc #0",
    ".size _start, . - _start",
    ".type setup, %function",
    "setup:",
    "  mov x0, #7",
    "  ret",
    ".size setup, . - setup",
    ".type work, %function",
    "work:",
    // A function that calls and then returns has to keep its own return address;
    // these three do it in a callee-saved register rather than on the stack, so
    // the fixture exercises nested returns without depending on a stack frame.
    "  mov x19, x30",
    "  bl helper",
    "  mov x30, x19",
    "  ret",
    ".size work, . - work",
    ".type helper, %function",
    "helper:",
    "  mov x0, #3",
    "  ret",
    ".size helper, . - helper",
    ".type flush, %function",
    "flush:",
    "  mov x20, x30",
    "  bl emit",
    "  mov x30, x20",
    "  ret",
    ".size flush, . - flush",
    ".type emit, %function",
    "emit:",
    "  mov x21, x30",
    "  bl put",
    "  mov x30, x21",
    "  ret",
    ".size emit, . - emit",
    ".type put, %function",
    "put:",
    "  mov x0, #1",
    "  adrp x1, text",
    "  add x1, x1, :lo12:text",
    "  mov x2, #5",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  ret",
    ".size put, . - put",
    ".section .rodata",
    "text:",
    ".ascii \"late\\n\"",
    nr_exit_group = const abi::syscall::SYS_EXIT_GROUP,
    nr_write = const abi::syscall::SYS_WRITE,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
