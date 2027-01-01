//! Guest fixture 15: a supervisor call that returns, and then another one.
//!
//! `_start` writes `hello\n` to descriptor 1 and then asks to exit. The write
//! returns to the guest, so the emulator has to find the instruction after the
//! `svc` and enter the engine there, which is the whole point of the fixture:
//! the two calls carry the same encoding, and the one that returns is not the
//! last one in the image.
//!
//! The image is linked with `--no-relax` so the `adrp`/`add` pair that computes
//! the buffer address survives: without it `lld` turns the pair into `nop`/`adr`,
//! and `ADR` is not decoded.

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
    "  mov x8, #{nr_write}",
    "  mov x0, #1",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #6",
    "  svc #0",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    "message:",
    "  .ascii \"hello\\n\"",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
