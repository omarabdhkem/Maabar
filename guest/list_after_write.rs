//! Guest fixture 42: write a file, then list the directory it went into.
//!
//! The shape the live listing was built for: open the directory, *then* create a
//! file in it, *then* read the listing. A snapshot taken at the open would not have
//! the new name in it, and this is the only fixture that asks for that order.
//!
//! It prints every name it finds, one per line, and leaves the judgement to the
//! test: a guest that checked the name itself would have to spell it in
//! instructions, and the point here is the listing, not the comparison.
//!
//! Exit status: 0 when the listing was walked to its end, 3 when the directory
//! would not open, 4 when the file could not be made, 5 when the write was short,
//! 6 when a record's length was zero.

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

/// `O_WRONLY|O_CREAT`: open for writing, making the file if it is not there.
const CREATE_WRITE: u64 = abi::O_WRONLY | abi::O_CREAT;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    // openat(".", O_RDONLY|O_DIRECTORY, 0) first, so the listing is opened before
    // the file exists.
    "  mov x0, #-100",
    "  adrp x1, here",
    "  add x1, x1, :lo12:here",
    "  mov x2, #{odirectory}",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail3",
    "  mov x19, x0",
    // openat("made.txt", O_CREAT|O_WRONLY, 0644)
    "  mov x0, #-100",
    "  adrp x1, made",
    "  add x1, x1, :lo12:made",
    "  mov x2, #{create_write}",
    "  mov x3, #0644",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail4",
    "  mov x20, x0",
    "  mov x0, x20",
    "  adrp x1, one_byte",
    "  add x1, x1, :lo12:one_byte",
    "  mov x2, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail5",
    "  mov x0, x20",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail5",
    "next_buffer:",
    // getdents64(dir, buffer, 512)
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #512",
    "  mov x8, #{nr_getdents64}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le done",
    "  mov x21, x0",
    "  adrp x22, buffer",
    "  add x22, x22, :lo12:buffer",
    "next_record:",
    "  cmp x21, #0",
    "  b.le next_buffer",
    "  add x23, x22, #19",
    "  ldrh w25, [x22, #16]",
    "  cbz w25, fail6",
    // strlen(name), then write(1, name, length) and a newline
    "  mov x24, #0",
    "measure:",
    "  ldrb w26, [x23, x24]",
    "  cbz w26, measured",
    "  add x24, x24, #1",
    "  b measure",
    "measured:",
    "  mov x0, #1",
    "  mov x1, x23",
    "  mov x2, x24",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x0, #1",
    "  adrp x1, newline",
    "  add x1, x1, :lo12:newline",
    "  mov x2, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  add x22, x22, x25",
    "  sub x21, x21, x25",
    "  b next_record",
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
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "here:",
    ".asciz \".\"",
    "made:",
    ".asciz \"made.txt\"",
    "newline:",
    ".ascii \"\\n\"",
    "one_byte:",
    ".ascii \"x\"",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 512",
    odirectory = const abi::O_DIRECTORY,
    create_write = const CREATE_WRITE,
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_getdents64 = const abi::syscall::SYS_GETDENTS64,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
