//! Guest fixture 54: an image linked where it says it is.
//!
//! Every other fixture here is linked at a base the linker chose, so a loader that
//! placed segments at a base of its own would still pass them. This one is linked at
//! `0x400000` - the address busybox's first `PT_LOAD` names - so a test can assert
//! that the address space maps the image at the addresses in its own headers.
//!
//! It exits 7 so a run that reaches it is distinguishable from one that never did.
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
    // Read the marker this image carries and exit with it: a byte that came from
    // the image's own segment, at the address the image named for it.
    "  adrp x1, marker",
    "  add x1, x1, :lo12:marker",
    "  ldrb w0, [x1]",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".data",
    ".p2align 3",
    "marker:",
    ".byte 7",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
