//! Guest fixture 37: a real file, read through the file model.
//!
//! `openat` of a path under the root the run was given opens the host file,
//! `read` puts its bytes in the guest's own memory, and `write` sends them to
//! standard output. The bytes are whatever the test put in the file, so a run
//! that prints them has proved the path from the guest's pointer to the host's
//! file and back.
//!
//! Exit status: 0 when the bytes were read and written, 3 when the open was
//! refused, 4 when the read was, 5 when the write was.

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
    // openat(AT_FDCWD, "/hello.txt", O_RDONLY, 0)
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_open",
    "  mov x19, x0",
    // read(fd, buffer, 64)
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #64",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le fail_read",
    "  mov x2, x0",
    // write(1, buffer, n)
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x8, #{nr_write}",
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
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"/hello.txt\"",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 64",
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_read = const abi::syscall::SYS_READ,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
