//! Guest fixture 47: a directory, then a program.
//!
//! `chdir("/sub")` and then `execve("/second", ...)`. The new image inherits the
//! process, so it inherits the directory too: a relative open in the second image
//! lands under `/sub` only if the exec kept it.
//!
//! Exit status: 3 when the `chdir` was refused, otherwise the errno of a refused
//! `execve`, which the fixture exits with because a successful one does not return.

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
    // chdir("/sub")
    "  adrp x0, sub",
    "  add x0, x0, :lo12:sub",
    "  mov x8, #{nr_chdir}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_chdir",
    // execve("/second", argv, envp)
    "  adrp x0, path",
    "  add x0, x0, :lo12:path",
    "  adrp x1, argv",
    "  add x1, x1, :lo12:argv",
    "  adrp x2, envp",
    "  add x2, x2, :lo12:envp",
    "  mov x8, #{nr_execve}",
    "  svc #0",
    "  neg x0, x0",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "fail_chdir:",
    "  mov x0, #3",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    ".section .rodata",
    "sub:",
    ".asciz \"/sub\"",
    "path:",
    ".asciz \"/second\"",
    ".section .data",
    ".p2align 3",
    "argv:",
    ".quad path",
    ".quad 0",
    "envp:",
    ".quad 0",
    nr_chdir = const abi::syscall::SYS_CHDIR,
    nr_execve = const abi::syscall::SYS_EXECVE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
