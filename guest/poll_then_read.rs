//! Guest fixture 53: a socket read that waits for the poll that says it can.
//!
//! A guest that expects to block cannot block here: a read on an empty socket
//! answers `EAGAIN`. So the shape a program uses is poll, then read, and this
//! fixture is that shape over a socket pair, both of whose ends are in this run.
//!
//! The bare read first is the half that would fail if readiness were wrong in the
//! direction of "not ready": the guest is told `EAGAIN` while there is nothing, and
//! the poll that follows must report `POLLIN` once there is something. The other
//! direction - a poll that says ready and then has nothing to read - is the one that
//! hangs a program, and it is a unit test rather than a fixture because a fixture
//! that hangs is a fixture that stops the run instead of failing it.
//!
//! Exit status: 0 when the poll said ready and the read got the bytes, 3 when the
//! pair was not made, 4 when the empty read was not EAGAIN, 5 when the write was
//! short, 6 when the poll answered something other than one descriptor ready, 7 when
//! the poll said ready without POLLIN, 8 when the read after the poll was not five
//! bytes, 9 when the output write failed.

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
    // socketpair(AF_UNIX, SOCK_STREAM, 0, pair)
    "  adrp x0, pair",
    "  add x0, x0, :lo12:pair",
    "  mov x3, x0",
    "  mov x0, #1",
    "  mov x1, #1",
    "  mov x2, #0",
    "  mov x8, #{nr_socketpair}",
    "  svc #0",
    "  cbnz x0, fail3",
    "  adrp x19, pair",
    "  add x19, x19, :lo12:pair",
    // read(second, buffer, 16): nothing has been written, so EAGAIN
    "  ldr w0, [x19, #4]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #-11",
    "  b.ne fail4",
    // write(first, "poll\n", 5)
    "  ldr w0, [x19]",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #5",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #5",
    "  b.ne fail5",
    // The pollfd: the second end, asking for POLLIN.
    "  adrp x20, watch",
    "  add x20, x20, :lo12:watch",
    "  ldr w0, [x19, #4]",
    "  str w0, [x20]",
    "  mov w1, #1",
    "  strh w1, [x20, #4]",
    // ppoll(watch, 1, &timeout, 0, 0)
    "  mov x0, x20",
    "  mov x1, #1",
    "  adrp x2, timeout",
    "  add x2, x2, :lo12:timeout",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_ppoll}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail6",
    "  ldrh w1, [x20, #6]",
    "  and w1, w1, #1",
    "  cbz w1, fail7",
    // read(second, buffer, 16): the bytes the poll promised
    "  ldr w0, [x19, #4]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #5",
    "  b.ne fail8",
    "  mov x20, x0",
    // write(1, buffer, n)
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, x20",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, x20",
    "  b.ne fail9",
    "  mov x0, #0",
    "  b done",
    "fail3:",
    "  mov x0, #3",
    "  b done",
    "fail4:",
    "  mov x0, #4",
    "  b done",
    "fail5:",
    "  mov x0, #5",
    "  b done",
    "fail6:",
    "  mov x0, #6",
    "  b done",
    "fail7:",
    "  mov x0, #7",
    "  b done",
    "fail8:",
    "  mov x0, #8",
    "  b done",
    "fail9:",
    "  mov x0, #9",
    "  b done",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "message:",
    ".ascii \"poll\\n\"",
    ".data",
    ".p2align 3",
    "pair:",
    ".word 0",
    ".word 0",
    "watch:",
    ".word 0",
    ".word 0",
    "timeout:",
    ".word 1",
    ".word 0",
    "buffer:",
    ".zero 16",
    nr_socketpair = const abi::syscall::SYS_SOCKETPAIR,
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_ppoll = const abi::syscall::SYS_PPOLL,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
