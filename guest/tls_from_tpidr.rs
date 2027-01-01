//! Guest fixture 55: a guest that finds its own thread-local block.
//!
//! `tls_read` is handed the block's address in `X0` because `MRS Xt, TPIDR_EL0`
//! read as a constant zero when that fixture was written. A real program does not get
//! that help: glibc-static finds `errno` by reading `TPIDR_EL0`, so if that reads zero
//! every static binary dies before `main`. This fixture takes the instruction the
//! ABI actually uses.
//!
//! The block is 40 bytes of `.tdata` in a 160-byte block aligned to 16, so 120 bytes of
//! `.tbss` the file does not supply: the linker pads the `.tbss` start to the segment's
//! alignment, which is why this is 160 rather than busybox's 152. The exact 152-at-16
//! case is proved by the busybox run itself, not by this fixture.
//!
//! Exit status: 55 when the thread pointer was non-zero, the first word read 21 and
//! the first `.tbss` byte read 0; 1 when the thread pointer read zero; 2 when the
//! `.tdata` word was wrong; 3 when the `.tbss` tail was not zero-filled.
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
    // mrs x1, tpidr_el0
    "  mrs x1, tpidr_el0",
    "  cbz x1, fail_zero",
    // The block ends at the thread pointer, so its first word is 152 bytes below it.
    "  sub x0, x1, #160",
    "  ldr x2, [x0]",
    "  mov x3, #21",
    "  cmp x2, x3",
    "  b.ne fail_data",
    // The first .tbss byte, 40 bytes into the block, must be zero.
    "  ldrb w4, [x0, #40]",
    "  cbnz w4, fail_tail",
    "  mov x0, #55",
    "  b done",
    "fail_zero:",
    "  mov x0, #1",
    "  b done",
    "fail_data:",
    "  mov x0, #2",
    "  b done",
    "fail_tail:",
    "  mov x0, #3",
    "  b done",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    // 40 bytes of thread-local image: one word of 21 and 32 bytes of zeros.
    ".section .tdata,\"awT\",@progbits",
    ".p2align 4",
    ".global tls_first",
    ".type tls_first, %object",
    "tls_first:",
    "  .quad 21",
    "  .skip 32",
    ".size tls_first, . - tls_first",
    // 112 more bytes the file does not supply, so the block is 152 in memory.
    ".section .tbss,\"awT\",@nobits",
    ".p2align 4",
    ".global tls_rest",
    ".type tls_rest, %object",
    "tls_rest:",
    "  .skip 112",
    ".size tls_rest, . - tls_rest",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
