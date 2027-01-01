//! Guest fixture 49: a process that becomes two.
//!
//! `pipe2` makes a pipe, `clone` makes the child, and the two sides do different
//! things with what they were given. The child writes `child\n` into the pipe and
//! exits 7; the parent reads the pipe, writes what it read to standard output, and
//! exits 9. The parent also checks a word in its own data segment: the child set it
//! to 1 before it wrote, so a parent that reads zero has a memory of its own, and a
//! parent that reads one is sharing the child's.
//!
//! Exit status: 9 when the parent read the child's bytes and its own memory is its
//! own, 6 when the child's store reached the parent, 8 when the read found nothing,
//! 3 when the pipe could not be made.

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
    // pipe2(fds, 0)
    "  adrp x0, fds",
    "  add x0, x0, :lo12:fds",
    "  mov x1, #0",
    "  mov x8, #{nr_pipe2}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_pipe",
    // clone(SIGCHLD, 0, 0, 0, 0): the emulator answers a fork either way
    "  mov x0, #17",
    "  mov x1, #0",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_clone}",
    "  svc #0",
    "  cbz x0, child",
    // parent: read(fds[0], buffer, 64)
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #64",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le fail_read",
    "  mov x2, x0",
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x8, #{nr_write}",
    "  svc #0",
    // the parent's own word: the child's store must not be here
    "  adrp x9, word",
    "  add x9, x9, :lo12:word",
    "  ldr w10, [x9]",
    "  cbz w10, parent_ok",
    "  mov x0, #6",
    "  b done",
    "parent_ok:",
    "  mov x0, #9",
    "  b done",
    "fail_pipe:",
    "  mov x0, #3",
    "  b done",
    "fail_read:",
    "  mov x0, #8",
    "  b done",
    // child: word = 1, then write(fds[1], message, 6), then exit 7
    "child:",
    "  adrp x9, word",
    "  add x9, x9, :lo12:word",
    "  mov w10, #1",
    "  str w10, [x9]",
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9, #4]",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #6",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x0, #7",
    "  b done",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    ".section .rodata",
    "message:",
    ".asciz \"child\\n\"",
    ".section .data",
    ".p2align 3",
    "fds:",
    ".zero 8",
    "word:",
    ".zero 4",
    "buffer:",
    ".zero 64",
    nr_pipe2 = const abi::syscall::SYS_PIPE2,
    nr_clone = const abi::syscall::SYS_CLONE,
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
