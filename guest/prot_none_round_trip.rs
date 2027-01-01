//! Guest fixture 36: a page protected no-access and protected back holds what
//! it held.
//!
//! Enforcing `PROT_NONE` means taking the page out of the engine's guest memory,
//! and the cheap version of that throws the bytes away: a guest that protects a
//! page, unprotects it, and reads it back would find zeros where its own data
//! was. That is the same class of defect as not enforcing it at all - a wrong
//! value that nothing stops - so this fixture walks the round trip.
//!
//! Exit status is the first step that failed: 1 when the first `mprotect`
//! refused, 2 when the second did, 3 when the value did not survive, 4 when a
//! page of the same reservation that was never written did not come back zero.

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
    // mmap(NULL, 0x2000, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS, 0, 0)
    "  mov x0, #0",
    "  mov x1, #0x2000",
    "  mov x2, #3",
    "  mov x3, #0x22",
    "  mov x4, #0",
    "  mov x5, #0",
    "  mov x8, #{nr_mmap}",
    "  svc #0",
    "  mov x19, x0",
    // Two words in the first page, and nothing in the second.
    "  mov x1, #0x5a",
    "  str x1, [x19]",
    "  mov x1, #0xa5",
    "  str x1, [x19, #8]",
    // mprotect(both pages, PROT_NONE)
    "  mov x0, x19",
    "  mov x1, #0x2000",
    "  mov x2, #0",
    "  mov x8, #{nr_mprotect}",
    "  svc #0",
    "  cbnz x0, fail1",
    // mprotect(both pages, PROT_READ|PROT_WRITE)
    "  mov x0, x19",
    "  mov x1, #0x2000",
    "  mov x2, #3",
    "  mov x8, #{nr_mprotect}",
    "  svc #0",
    "  cbnz x0, fail2",
    // The words the guest wrote are still there.
    "  ldr x2, [x19]",
    "  mov x3, #0x5a",
    "  cmp x2, x3",
    "  b.ne fail3",
    "  ldr x2, [x19, #8]",
    "  mov x3, #0xa5",
    "  cmp x2, x3",
    "  b.ne fail3",
    // And the page nothing wrote is still zero.
    "  add x4, x19, #0x1000",
    "  ldr x2, [x4]",
    "  cbnz x2, fail4",
    "  mov x0, #0",
    "  b done",
    "fail1:",
    "  mov x0, #1",
    "  b done",
    "fail2:",
    "  mov x0, #2",
    "  b done",
    "fail3:",
    "  mov x0, #3",
    "  b done",
    "fail4:",
    "  mov x0, #4",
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
