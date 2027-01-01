//! Guest fixture 35: a page the guest protects no-access faults when touched.
//!
//! The sequence a guard page is made of, and the one that used to be silent:
//! map a page read-write, write to it, protect it `PROT_NONE`, then write to it
//! again. A kernel stops the process there with the address of the store. This
//! emulator used to go on and let the second store land, so the run ended at
//! this fixture's own exit, status 7.
//!
//! There is no exit path for success on purpose: if the store after the
//! `mprotect` is allowed, the guest reaches `mov x0, #7` and says so.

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
    // mmap(NULL, 0x1000, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS, 0, 0)
    "  mov x0, #0",
    "  mov x1, #0x1000",
    "  mov x2, #3",
    "  mov x3, #0x22",
    "  mov x4, #0",
    "  mov x5, #0",
    "  mov x8, #{nr_mmap}",
    "  svc #0",
    "  mov x19, x0",
    // A store into the fresh page, so the page holds something before it is
    // protected: the fault below must not be about a page nothing ever wrote.
    "  mov x1, #0x5a",
    "  str x1, [x19]",
    // mprotect(page, 0x1000, PROT_NONE)
    "  mov x0, x19",
    "  mov x1, #0x1000",
    "  mov x2, #0",
    "  mov x8, #{nr_mprotect}",
    "  svc #0",
    "  cbnz x0, failed",
    // The store that has to fault.
    "  mov x1, #0x5b",
    "  str x1, [x19]",
    // Reached only when the protected page accepted a store.
    "  mov x0, #7",
    "  b done",
    "failed:",
    "  mov x0, #1",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    nr_mmap = const abi::syscall::SYS_MMAP,
    nr_mprotect = const abi::syscall::SYS_MPROTECT,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
