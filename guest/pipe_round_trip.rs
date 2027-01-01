//! Guest fixture 40: bytes through a pipe, and out the other side.
//!
//! pipe2 makes the pipe, the write end takes six bytes, the write end closes, the
//! read end takes them back and standard output gets them. The close before the
//! read is the part that matters: with the writer still open an empty read would
//! have waited, and this emulator answers `EAGAIN` rather than waiting. So this
//! fixture is the shape a real program uses a pipe for - write, close, read - and
//! not a shape that only works because the bytes happen to be there.
//!
//! Exit status: 0 when the bytes made the round trip, 3 when the pipe was not
//! made, 4 when the write was short, 5 when the close failed, 6 when the read was
//! not six bytes, 7 when the output write failed.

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
    // pipe2(array, 0)
    "  adrp x0, ends",
    "  add x0, x0, :lo12:ends",
    "  mov x1, #0",
    "  mov x8, #{nr_pipe2}",
    "  svc #0",
    "  cbnz x0, fail3",
    // write(write_end, "piped\n", 6)
    "  adrp x19, ends",
    "  add x19, x19, :lo12:ends",
    "  ldr w0, [x19, #4]",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #6",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #6",
    "  b.ne fail4",
    // close(write_end)
    "  ldr w0, [x19, #4]",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail5",
    // read(read_end, buffer, 16)
    "  ldr w0, [x19]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #6",
    "  b.ne fail6",
    "  mov x20, x0",
    // write(1, buffer, n)
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, x20",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, x20",
    "  b.ne fail7",
    // close(read_end), so the pipe has no ends left and goes away
    "  ldr w0, [x19]",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail5",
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
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "message:",
    ".ascii \"piped\\n\"",
    ".data",
    ".p2align 3",
    "ends:",
    ".word 0",
    ".word 0",
    "buffer:",
    ".zero 16",
    nr_pipe2 = const abi::syscall::SYS_PIPE2,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_read = const abi::syscall::SYS_READ,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
