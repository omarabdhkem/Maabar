//! Guest fixture 46: a file named by a relative path.
//!
//! `openat(AT_FDCWD, "rel.txt", O_RDONLY, 0)` resolves against the process's working
//! directory rather than the root, which is what makes it a test of the directory a
//! process carries: after an `exec` the guest's own `chdir` still decides where a
//! relative path lands.
//!
//! Exit status: 0 when the bytes were read and written, 3 when the open was refused,
//! 4 when the read was, 5 when the write was.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #56",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_open",
    "  mov x19, x0",
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #64",
    "  mov x8, #63",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le fail_read",
    "  mov x2, x0",
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x8, #64",
    "  svc #0",
    "  cmp x0, x2",
    "  b.ne fail_write",
    "  mov x0, #0",
    "  b done",
    "fail_open:",
    "  mov x0, #3",
    "  b done",
    "fail_read:",
    "  mov x0, #4",
    "  b done",
    "fail_write:",
    "  mov x0, #5",
    "done:",
    "  mov x8, #93",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"rel.txt\"",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 64",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
