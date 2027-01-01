//! Guest fixture 38: a directory, listed.
//!
//! `openat` with `O_DIRECTORY` gives a descriptor on a listing, `getdents64` reads
//! it a buffer at a time, and each record's name is written to standard output with
//! a newline after it. The names and their order come out of the record's own
//! `d_reclen` and `d_name` fields, so a wrong offset anywhere in this emulator's
//! record makes the fixture print garbage or run off the buffer rather than pass.
//!
//! Exit status: 0 when the listing was walked to its end, 3 when the open was
//! refused, 4 when a record's length was zero (which would loop forever), 5 when a
//! write failed.

#![no_std]
#![no_main]

use core::arch::global_asm;

// The guest's open flags, from the fixture tree's one header. A fixture that names
// a flag by its number is describing the machine that built it, not the machine it
// is for.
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
    // openat(AT_FDCWD, "/", O_RDONLY|O_DIRECTORY, 0)
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #{odirectory}",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_open",
    "  mov x19, x0",
    "next_buffer:",
    // getdents64(fd, buffer, 512)
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #512",
    "  mov x8, #{nr_getdents64}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le done",
    "  mov x20, x0",
    "  adrp x21, buffer",
    "  add x21, x21, :lo12:buffer",
    "next_record:",
    "  cmp x20, #0",
    "  b.le next_buffer",
    // The record's name starts nineteen bytes in; its length is at offset 16.
    "  add x22, x21, #19",
    "  ldrh w25, [x21, #16]",
    "  cbz w25, fail_length",
    // strlen(name)
    "  mov x23, #0",
    "measure:",
    "  ldrb w24, [x22, x23]",
    "  cbz w24, measured",
    "  add x23, x23, #1",
    "  b measure",
    "measured:",
    // write(1, name, length)
    "  mov x0, #1",
    "  mov x1, x22",
    "  mov x2, x23",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, x23",
    "  b.ne fail_write",
    // write(1, "\n", 1)
    "  mov x0, #1",
    "  adrp x1, newline",
    "  add x1, x1, :lo12:newline",
    "  mov x2, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail_write",
    // On to the next record: the length is the stride, and the buffer's remaining
    // bytes go down by it.
    "  add x21, x21, x25",
    "  sub x20, x20, x25",
    "  b next_record",
    "fail_open:",
    "  mov x0, #3",
    "  b done",
    "fail_length:",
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
    ".asciz \"/\"",
    "newline:",
    ".ascii \"\\n\"",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 512",
    odirectory = const abi::O_DIRECTORY,
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_getdents64 = const abi::syscall::SYS_GETDENTS64,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
