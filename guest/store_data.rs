//! Guest fixture 3: a store into a data segment the loader mapped.
//!
//! The image carries a writable `SLOT` whose initial bytes come from the file,
//! not from zero fill: `15` in the first word. `_start` takes the address of
//! `SLOT` in `X0`, the way a loader hands a guest an address, reads the initial
//! value, overwrites it with `40`, reads it back, and returns their sum, so the
//! value is 55 only if the file's bytes were mapped and the store landed.
//!
//! The fixture does not reach `SLOT` with `adrp` and `add`. At the pinned engine
//! commit the decoder accepts `ADRP` but not `ADR`, and `lld` relaxes the
//! `adrp`/`add :lo12:` pair into `nop`/`adr` when the target is close enough,
//! which makes the ordinary sequence untranslatable. `docs/ENGINE-FINDINGS.md`
//! records it.

#![no_std]
#![no_main]

use core::arch::global_asm;

#[unsafe(no_mangle)]
pub static mut SLOT: [u64; 4] = [15, 0, 0, 0];

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    "  ldr x2, [x0]",
    "  mov x1, #40",
    "  str x1, [x0]",
    "  ldr x3, [x0]",
    "  add x0, x2, x3",
    "  ret",
    ".size _start, . - _start",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
