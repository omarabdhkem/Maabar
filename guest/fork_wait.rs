//! Guest fixture 50: a parent that waits for its child, twice.
//!
//! `pipe2`, `clone`, and then the parent does what a program that forks does: waits
//! for the child, reads the status the child exited with, and waits again. The child
//! writes `child\n` into the pipe and exits 7.
//!
//! The second wait is the point. A child that has been reaped is gone, so the second
//! wait must answer `ECHILD` (-10) rather than the same status a second time - that
//! is the difference between a zombie and a child that never died.
//!
//! Exit status: 9 when the wait gave the child's pid, the status decoded to 7, the
//! second wait was ECHILD and the pipe held the child's bytes; 11 when the pid was
//! wrong, 13 when the status was, 12 when the second wait was not ECHILD, 14 when the
//! read found nothing, 3 when the pipe could not be made.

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
    // clone(SIGCHLD, 0, 0, 0, 0)
    "  mov x0, #17",
    "  mov x1, #0",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_clone}",
    "  svc #0",
    "  cbz x0, child",
    // wait4(-1, &status, 0, 0)
    "  mov x0, #-1",
    "  adrp x1, status",
    "  add x1, x1, :lo12:status",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_wait4}",
    "  svc #0",
    "  cmp x0, #2",
    "  b.ne wrong_pid",
    // status >> 8 must be 7
    "  adrp x9, status",
    "  add x9, x9, :lo12:status",
    "  ldr w10, [x9]",
    "  lsr w10, w10, #8",
    "  and w10, w10, #0xff",
    "  cmp w10, #7",
    "  b.ne wrong_status",
    // wait4(-1, &status, 0, 0) again: ECHILD
    "  mov x0, #-1",
    "  adrp x1, status",
    "  add x1, x1, :lo12:status",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_wait4}",
    "  svc #0",
    "  cmn x0, #10",
    "  b.ne wrong_second_wait",
    // read(fds[0], buffer, 64) and write it out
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
    "  mov x0, #9",
    "  b done",
    "wrong_pid:",
    "  mov x0, #11",
    "  b done",
    "wrong_status:",
    "  mov x0, #13",
    "  b done",
    "wrong_second_wait:",
    "  mov x0, #12",
    "  b done",
    "fail_pipe:",
    "  mov x0, #3",
    "  b done",
    "fail_read:",
    "  mov x0, #14",
    "  b done",
    // child: write(fds[1], message, 6), exit 7
    "child:",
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
    "status:",
    ".zero 4",
    "buffer:",
    ".zero 64",
    nr_pipe2 = const abi::syscall::SYS_PIPE2,
    nr_clone = const abi::syscall::SYS_CLONE,
    nr_wait4 = const abi::syscall::SYS_WAIT4,
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
