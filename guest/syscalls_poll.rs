//! Guest fixture 30: a poll that has an answer, and one that does not.
//!
//! 1. `ppoll` with one descriptor asking for `POLLOUT` on standard output returns
//!    1 and puts `POLLOUT` in `revents`: the stream is writable, and that is true.
//! 2. The same descriptor asking for `POLLIN` with a zero timeout returns 0: the
//!    emulator gives the guest no input, so nothing is readable, ever.
//! 3. A descriptor that is not open comes back `POLLNVAL`, and it counts as ready.
//!
//! The exit status is the number of the first check that failed.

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
    "  adrp x19, pollfd",
    "  add x19, x19, :lo12:pollfd",
    "  adrp x20, zero_timeout",
    "  add x20, x20, :lo12:zero_timeout",
    // 1. POLLOUT on standard output.
    "  mov w3, #1",
    "  str w3, [x19]",
    "  mov w3, #4",
    "  strh w3, [x19, #4]",
    "  mov x0, x19",
    "  mov x1, #1",
    "  mov x2, x20",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_ppoll}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail1",
    "  ldrh w3, [x19, #6]",
    "  cmp w3, #4",
    "  b.ne fail1",
    // 2. POLLIN with a zero timeout: nothing is readable.
    "  mov w3, #1",
    "  str w3, [x19]",
    "  mov w3, #1",
    "  strh w3, [x19, #4]",
    "  mov x0, x19",
    "  mov x1, #1",
    "  mov x2, x20",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_ppoll}",
    "  svc #0",
    "  cbnz x0, fail2",
    "  ldrh w3, [x19, #6]",
    "  cbnz w3, fail2",
    // 3. A descriptor that was never opened: POLLNVAL, and it is ready.
    "  mov w3, #9",
    "  str w3, [x19]",
    "  mov w3, #1",
    "  strh w3, [x19, #4]",
    "  mov x0, x19",
    "  mov x1, #1",
    "  mov x2, x20",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_ppoll}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail3",
    "  ldrh w3, [x19, #6]",
    "  cmp w3, #0x20",
    "  b.ne fail3",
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
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".data",
    ".p2align 3",
    "pollfd:",
    ".zero 8",
    "zero_timeout:",
    ".zero 16",
    nr_ppoll = const abi::syscall::SYS_PPOLL,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
