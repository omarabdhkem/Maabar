//! Guest fixture: open a file, then run another program.
//!
//! `openat(AT_FDCWD, "/hello.txt", O_CLOEXEC, 0)` and then `execve("/second", ...)`. The
//! flags are O_CLOEXEC: the descriptor must not survive, so the second image either
//! finds descriptor 3 open or finds it closed, and it says which by its exit status.
//!
//! Exit status: 3 when the open was refused, otherwise the errno of a refused exec.

#![no_std]
#![no_main]

use core::arch::global_asm;

// The guest's open flags, from the fixture tree's one header. A fixture that names
// a flag by its number is describing the machine that built it, not the machine it
// is for.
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
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #{ocloexec}",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_open",
    "  adrp x0, second",
    "  add x0, x0, :lo12:second",
    "  adrp x1, argv",
    "  add x1, x1, :lo12:argv",
    "  adrp x2, envp",
    "  add x2, x2, :lo12:envp",
    "  mov x8, #{nr_execve}",
    "  svc #0",
    "  neg x0, x0",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "fail_open:",
    "  mov x0, #3",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"/hello.txt\"",
    "second:",
    ".asciz \"/second\"",
    ".section .data",
    ".p2align 3",
    "argv:",
    ".quad second",
    ".quad 0",
    "envp:",
    ".quad 0",
    ocloexec = const abi::O_CLOEXEC,
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_execve = const abi::syscall::SYS_EXECVE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
