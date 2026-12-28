//! Guest fixture 8: what the guest sees when it asks for the thread pointer.
//!
//! `_start` reads `TPIDR_EL0` and returns it. At the pinned engine commit both
//! backends lower that read to a constant zero, so this returns 0 even though
//! the image declares thread-local storage and the loader therefore built a
//! block and has a thread pointer for it. That is the gap
//! `docs/ENGINE-FINDINGS.md` records, and the test that runs this asserts the
//! zero on purpose: when the engine starts carrying a real thread pointer, the
//! test fails and has to be rewritten, which is what a sentinel is for.

#![no_std]
#![no_main]

use core::arch::global_asm;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  mrs x0, tpidr_el0",
    "  ret",
    ".size _start, . - _start",
    ".section .tdata,\"awT\",@progbits",
    ".p2align 3",
    ".global tls_word",
    ".type tls_word, %object",
    "tls_word:",
    "  .quad 7",
    ".size tls_word, . - tls_word",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
