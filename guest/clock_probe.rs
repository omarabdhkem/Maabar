//! Guest fixture: what the guest's own clock reads, through the two calls a libc uses.
//!
//! Writes the seconds each call answers as eight raw bytes on standard output, so the
//! harness can read them without the guest having to format a number. Two values, in
//! order: `clock_gettime(CLOCK_REALTIME)` and `gettimeofday`. A clock that answers a
//! plausible but wrong value is the expensive failure, because nothing about the
//! number looks wrong - only a comparison against the host's own clock catches it.

#![no_std]
#![no_main]

use core::arch::global_asm;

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
    "  sub sp, sp, #256",
    // clock_gettime(CLOCK_REALTIME, sp)
    "  mov x0, #0",
    "  mov x1, sp",
    "  mov x8, #{nr_clock_gettime}",
    "  svc #0",
    // write(1, sp, 8) - the seconds field of the timespec
    "  mov x0, #1",
    "  mov x1, sp",
    "  mov x2, #8",
    "  mov x8, #{nr_write}",
    "  svc #0",
    // gettimeofday(sp + 16, 0)
    "  add x1, sp, #16",
    "  mov x0, x1",
    "  mov x1, #0",
    "  mov x8, #{nr_gettimeofday}",
    "  svc #0",
    // write(1, sp + 16, 8) - the seconds field of the timeval
    "  mov x0, #1",
    "  add x1, sp, #16",
    "  mov x2, #8",
    "  mov x8, #{nr_write}",
    "  svc #0",
    // newfstatat(AT_FDCWD, "/data.txt", sp + 32, 0), then the same eight bytes of
    // st_mtim.tv_sec at offset 88, so the applet's own number can be compared with
    // the clock's inside one run.
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  add x2, sp, #32",
    "  mov x3, #0",
    "  mov x8, #{nr_newfstatat}",
    "  svc #0",
    "  mov x0, #1",
    "  add x1, sp, #120",
    "  mov x2, #8",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x0, #0",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".section .rodata",
    "path:",
    ".asciz \"/data.txt\"",
    ".text",
    ".size _start, . - _start",
    nr_clock_gettime = const abi::syscall::SYS_CLOCK_GETTIME,
    nr_newfstatat = const abi::syscall::SYS_NEWFSTATAT,
    nr_gettimeofday = const abi::syscall::SYS_GETTIMEOFDAY,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
