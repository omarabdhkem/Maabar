//! Guest fixture 22: the calls this emulator answers without doing anything.
//!
//! `set_tid_address` reports a thread id, `prctl` stores a name and reads it back
//! through a real buffer (the option it can honour),
//! `ioctl` says this descriptor is not a terminal, and `mprotect`, `sigaltstack`
//! and `rt_sigaction` succeed and change nothing. The status is the sum of the
//! answers with each made zero when it is right, plus the thread id: 1 when every
//! call returned what it is documented to return, and something else when one did
//! not. No branch is used, because a body is split at every exception instruction
//! and a branch across a split is refused.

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
    "  mov x8, #{nr_set_tid_address}",
    "  mov x0, #0",
    "  svc #0",
    "  mov x9, x0",
    // The name is set from a real buffer and read back into the other half of
    // it. A null pointer here proved only that the call returned zero: the
    // first version of this fixture passed exactly that and passed, while the
    // emulator stored sixteen zero bytes and called it a name.
    "  sub sp, sp, #32",
    "  movz x10, #0x6575",
    "  movk x10, #0x7473, lsl #16",
    "  str x10, [sp]",
    "  str x10, [sp, #8]",
    "  mov x8, #{nr_prctl}",
    "  mov x0, #15",
    "  mov x1, sp",
    "  svc #0",
    "  add x9, x9, x0",
    "  add x1, sp, #16",
    "  mov x8, #{nr_prctl}",
    "  mov x0, #16",
    "  svc #0",
    "  add x9, x9, x0",
    // Sixteen bytes compared without a branch: the difference of each half is
    // or-ed into the status, so a name that did not come back leaves it set.
    "  ldr x10, [sp]",
    "  ldr x11, [sp, #16]",
    "  eor x10, x10, x11",
    "  orr x9, x9, x10",
    "  ldr x10, [sp, #8]",
    "  ldr x11, [sp, #24]",
    "  eor x10, x10, x11",
    "  orr x9, x9, x10",
    "  mov x8, #{nr_ioctl}",
    "  mov x0, #1",
    "  mov x1, #0x5401",
    "  svc #0",
    "  add x0, x0, #25",
    "  add x9, x9, x0",
    "  mov x8, #{nr_mprotect}",
    "  mov x0, #0",
    "  mov x1, #0",
    "  mov x2, #0",
    "  svc #0",
    "  add x9, x9, x0",
    "  mov x8, #{nr_sigaltstack}",
    "  mov x0, #0",
    "  mov x1, #0",
    "  svc #0",
    "  add x9, x9, x0",
    "  mov x8, #{nr_rt_sigaction}",
    "  mov x0, #0",
    "  mov x1, #0",
    "  mov x2, #0",
    "  mov x3, #0",
    "  svc #0",
    "  add x9, x9, x0",
    "  mov x0, x9",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    nr_set_tid_address = const abi::syscall::SYS_SET_TID_ADDRESS,
    nr_prctl = const abi::syscall::SYS_PRCTL,
    nr_ioctl = const abi::syscall::SYS_IOCTL,
    nr_mprotect = const abi::syscall::SYS_MPROTECT,
    nr_sigaltstack = const abi::syscall::SYS_SIGALTSTACK,
    nr_rt_sigaction = const abi::syscall::SYS_RT_SIGACTION,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
