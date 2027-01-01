//! Guest fixture 27: the descriptor table is a table.
//!
//! Seven calls in a row, each of which the guest can only get right if the
//! emulator keeps a real table rather than three fixed streams:
//!
//! 1. `close(2)` returns 0.
//! 2. `write(2, ...)` after that returns -EBADF, not a count.
//! 3. `dup(1)` returns 2, the lowest free slot.
//! 4. `write(2, "y\n", 2)` now returns 2, and the bytes reach standard output.
//! 5. `fstat(1, &stat)` returns 0 and `st_mode` names a character device.
//! 6. `fcntl(1, F_GETFD)` returns 0, and nothing else.
//! 7. `read(0, buf, 4)` returns 0: the emulator gives the guest no input.
//!
//! The exit status is the number of the first check that failed, so a run that
//! prints `y` and exits 0 has passed all seven.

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
    "  adrp x19, statbuf",
    "  add x19, x19, :lo12:statbuf",
    // 1. close(2)
    "  mov x0, #2",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail1",
    // 2. write to the closed descriptor: -EBADF, which is -9.
    "  mov x0, #2",
    "  adrp x1, one_char",
    "  add x1, x1, :lo12:one_char",
    "  mov x2, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  add x3, x0, #9",
    "  cbnz x3, fail2",
    // 3. dup(1) takes the free slot, which is 2.
    "  mov x0, #1",
    "  mov x8, #{nr_dup}",
    "  svc #0",
    "  cmp x0, #2",
    "  b.ne fail3",
    // 4. and writing to 2 now writes to standard output.
    "  mov x0, #2",
    "  adrp x1, two_chars",
    "  add x1, x1, :lo12:two_chars",
    "  mov x2, #2",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #2",
    "  b.ne fail4",
    // 5. fstat(1, &stat): a character device.
    "  mov x0, #1",
    "  mov x1, x19",
    "  mov x8, #{nr_fstat}",
    "  svc #0",
    "  cbnz x0, fail5",
    "  ldr w3, [x19, #16]",
    "  and w3, w3, #0xf000",
    "  cmp w3, #0x2000",
    "  b.ne fail5",
    // 6. fcntl(1, F_GETFD) is zero.
    "  mov x0, #1",
    "  mov x1, #1",
    "  mov x8, #{nr_fcntl}",
    "  svc #0",
    "  cbnz x0, fail6",
    // 7. read(0, ...) is end of file.
    "  mov x0, #0",
    "  mov x1, x19",
    "  mov x2, #4",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cbnz x0, fail7",
    "  mov x0, #0",
    "  b done",
    "fail1:",
    "  mov x0, #1",
    "  b done",
    "fail2:",
    "  mov x0, #2",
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
    "one_char:",
    ".ascii \"x\"",
    "two_chars:",
    ".ascii \"y\\n\"",
    ".data",
    ".p2align 3",
    "statbuf:",
    ".zero 128",
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_dup = const abi::syscall::SYS_DUP,
    nr_fstat = const abi::syscall::SYS_FSTAT,
    nr_fcntl = const abi::syscall::SYS_FCNTL,
    nr_read = const abi::syscall::SYS_READ,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
