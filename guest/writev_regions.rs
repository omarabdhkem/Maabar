//! Guest fixture 23: `writev` over buffers in two different mapped regions.
//!
//! The vector says "hello" from `.text` and "world\n" from `.data`, which the
//! loader maps as two separate regions with different permissions. An emulator
//! that reads a buffer out of one contiguous image would get the second one wrong,
//! and one that assembles the vector before writing would get it right or write
//! nothing at all - never half a line.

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
    "  mov x8, #{nr_writev}",
    "  mov x0, #1",
    "  adrp x1, vectors",
    "  add x1, x1, :lo12:vectors",
    "  mov x2, #2",
    "  svc #0",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "text_part:",
    "  .ascii \"hello\"",
    ".data",
    ".p2align 3",
    "vectors:",
    "  .quad text_part",
    "  .quad 5",
    "  .quad data_part",
    "  .quad 6",
    "data_part:",
    "  .ascii \"world\\n\"",
    nr_writev = const abi::syscall::SYS_WRITEV,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
