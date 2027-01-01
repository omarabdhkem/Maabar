//! Guest fixture 366: a word the engine refuses for its register, not its shape.
//!
//! `add xzr, x0, x1` names register 31 in `Rd`. The engine lowers the add and then
//! refuses the register, and its error carries the offset and the register and no
//! word. That is the shape that used to be reported against whatever body happened
//! to be first in the list: an offset with no word matches every body long enough to
//! hold it, and in this image that is thousands.
//!
//! The fixture exists so the report can be checked: the refusal must name the
//! register and the offset, and must not name a body or an address.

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
    "  mov x0, #1",
    "  mov x1, #2",
    "  add xzr, x0, x1",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    ".size _start, . - _start",
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
