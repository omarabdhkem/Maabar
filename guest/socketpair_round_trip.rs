//! Guest fixture 51: bytes through a socket pair, and the answer before them.
//!
//! socketpair makes two ends of one socket, both inside this run. The read before
//! anything is written is the part that matters: it answers `EAGAIN` (-11) rather
//! than waiting, because there is no other thread here to write while a read sits
//! there. Then the write end takes five bytes, the read end takes them back, and
//! standard output gets them.
//!
//! Exit status: 0 when the pair carried the bytes, 3 when the pair was not made, 4
//! when the empty read was not EAGAIN, 5 when the write was short, 6 when the read
//! was not five bytes, 7 when the output write failed.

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
    // socketpair(AF_UNIX, SOCK_STREAM, 0, pair): the array's address goes in X3,
    // which is the fourth argument, before X0 is overwritten with the family.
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
    // write(first, "sock\n", 5)
    "  ldr w0, [x19]",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #5",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #5",
    "  b.ne fail5",
    // read(second, buffer, 16)
    "  ldr w0, [x19, #4]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #5",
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
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "message:",
    ".ascii \"sock\\n\"",
    ".data",
    ".p2align 3",
    "pair:",
    ".word 0",
    ".word 0",
    "buffer:",
    ".zero 16",
    nr_socketpair = const abi::syscall::SYS_SOCKETPAIR,
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
