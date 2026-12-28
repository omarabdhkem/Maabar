//! Guest fixture 7: the thread-local block the loader built.
//!
//! The image declares 8 bytes of thread-local storage in `.tdata`, holding `21`,
//! and 8 bytes in `.tbss`, which the file does not supply. `_start` takes the
//! thread pointer in `X0` and addresses the block the way the ABI does, at
//! negative offsets from it: the two words at `TP - 16` and `TP - 8`, which is
//! where a 16-byte block ends. It returns their sum plus 34, so the value is 55
//! only if the loader copied the file's bytes into the block, zero-filled the
//! tail, and put the thread pointer at the block's end.
//!
//! It is handed the block's address in a register because the guest cannot ask
//! for it: `MRS Xt, TPIDR_EL0` reads as a constant zero in both engine backends
//! at the pinned commit, so a thread cannot find its own block.
//! `docs/ENGINE-FINDINGS.md` records that.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  sub x0, x0, #16",
    "  ldr x1, [x0]",
    "  ldr x2, [x0, #8]",
    "  add x0, x1, x2",
    "  add x0, x0, #34",
    "  ret",
    ".size _start, . - _start",
    ".section .tdata,\"awT\",@progbits",
    ".p2align 3",
    ".global tls_word",
    ".type tls_word, %object",
    "tls_word:",
    "  .quad 21",
    ".size tls_word, . - tls_word",
    ".section .tbss,\"awT\",@nobits",
    ".p2align 3",
    ".global tls_tail",
    ".type tls_tail, %object",
    "tls_tail:",
    "  .skip 8",
    ".size tls_tail, . - tls_tail",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
