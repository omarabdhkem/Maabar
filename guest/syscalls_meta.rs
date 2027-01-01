//! Guest fixture 29: the calls that describe the process to itself.
//!
//! Six answers a guest can only get right if the emulator reports what it actually
//! does rather than what a host would:
//!
//! 1. `lseek(1, 0, SEEK_SET)` is `-ESPIPE`: a stream has no position.
//! 2. `uname(&buf)` returns 0 and names the machine `aarch64`.
//! 3. `getrlimit(RLIMIT_STACK, &lim)` reports the stack this emulator enforces.
//! 4. `prlimit64(0, RLIMIT_STACK, 0, &lim)` reports the same number.
//! 5. `gettimeofday(&tv, 0)` returns 0 and a wall clock that has happened.
//! 6. `set_robust_list(&head, 24)` returns 0.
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
    "  adrp x19, buffer",
    "  add x19, x19, :lo12:buffer",
    // 1. lseek on a stream: -ESPIPE, which is -29.
    "  mov x0, #1",
    "  mov x1, #0",
    "  mov x2, #0",
    "  mov x8, #{nr_lseek}",
    "  svc #0",
    "  add x3, x0, #29",
    "  cbnz x3, fail1",
    // 2. uname: the machine name starts with 'a' for aarch64, at offset 260.
    "  mov x0, x19",
    "  mov x8, #{nr_uname}",
    "  svc #0",
    "  cbnz x0, fail2",
    "  ldrb w3, [x19, #260]",
    "  cmp w3, #0x61",
    "  b.ne fail2",
    // 3. getrlimit(RLIMIT_STACK): 65536 bytes, which is what the loader maps.
    "  mov x0, #3",
    "  mov x1, x19",
    "  mov x8, #{nr_getrlimit}",
    "  svc #0",
    "  cbnz x0, fail3",
    "  ldr x3, [x19]",
    "  mov x4, #1",
    "  lsl x4, x4, #16",
    "  cmp x3, x4",
    "  b.ne fail3",
    // 4. prlimit64 reports the same number for the old limit.
    "  mov x0, #0",
    "  mov x1, #3",
    "  mov x2, #0",
    "  mov x3, x19",
    "  mov x8, #{nr_prlimit64}",
    "  svc #0",
    "  cbnz x0, fail4",
    "  ldr x3, [x19]",
    "  mov x4, #1",
    "  lsl x4, x4, #16",
    "  cmp x3, x4",
    "  b.ne fail4",
    // 5. gettimeofday: a wall clock that has happened.
    "  mov x0, x19",
    "  mov x1, #0",
    "  mov x8, #{nr_gettimeofday}",
    "  svc #0",
    "  cbnz x0, fail5",
    "  ldr x3, [x19]",
    "  cbz x3, fail5",
    // 6. set_robust_list.
    "  mov x0, x19",
    "  mov x1, #24",
    "  mov x8, #{nr_set_robust_list}",
    "  svc #0",
    "  cbnz x0, fail6",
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
    "  b done",
    "fail5:",
    "  mov x0, #5",
    "  b done",
    "fail6:",
    "  mov x0, #6",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 512",
    nr_lseek = const abi::syscall::SYS_LSEEK,
    nr_uname = const abi::syscall::SYS_UNAME,
    nr_getrlimit = const abi::syscall::SYS_GETRLIMIT,
    nr_prlimit64 = const abi::syscall::SYS_PRLIMIT64,
    nr_gettimeofday = const abi::syscall::SYS_GETTIMEOFDAY,
    nr_set_robust_list = const abi::syscall::SYS_SET_ROBUST_LIST,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
