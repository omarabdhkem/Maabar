//! Guest fixture 44: a program that asks for another program.
//!
//! `execve` of `/second` under the root the run was given. A successful exec does
//! not return, so this fixture has no success path: the only way it reaches the
//! `exit` below is a refusal, and the status it leaves is the errno it was given,
//! which is how the tests read `EACCES`, `ENOENT` and `ENOEXEC` back out of a run.
//!
//! `argv` carries the path as `argv[0]` and the word `carried` as `argv[1]`, so a
//! test can tell that the guest's own vector reached the new image rather than one
//! the emulator made up.
//!
//! Exit status: the errno, when the exec was refused.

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
    // execve("/second", argv, envp)
    "  adrp x0, path",
    "  add x0, x0, :lo12:path",
    "  adrp x1, argv",
    "  add x1, x1, :lo12:argv",
    "  adrp x2, envp",
    "  add x2, x2, :lo12:envp",
    "  mov x8, #{nr_execve}",
    "  svc #0",
    // Reached only when the call was refused: X0 is the negated errno.
    "  neg x0, x0",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    "  ret",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"/second\"",
    "carried:",
    ".asciz \"carried\"",
    ".section .data",
    ".p2align 3",
    "argv:",
    ".quad path",
    ".quad carried",
    ".quad 0",
    "envp:",
    ".quad 0",
    nr_execve = const abi::syscall::SYS_EXECVE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
