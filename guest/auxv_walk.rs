//! Guest fixture 24: walk the auxiliary vector and print what it found.
//!
//! The printed values are the evidence, not a struct on the host side that the
//! loader filled in and the test read back. Seven lines come out in one `write`,
//! each a letter, `=`, and the 64-bit value in hex:
//!
//! ```text
//! Z=0x0000000000001000  AT_PAGESZ  the page size libc will compute with
//! P=0x0000000000200040  AT_PHDR    where the program headers are
//! H=0x0000000000000038  AT_PHENT   bytes per header
//! N=0x0000000000000007  AT_PHNUM   how many headers
//! E=0x0000000000210180  AT_ENTRY   where the process was entered
//! R=0x...               AT_RANDOM  the first 8 bytes of the 16-byte canary seed
//! M=0x0000000000000001  1 when a PT_LOAD in the header table AT_PHDR names
//!                       covers AT_ENTRY, so the table, its count, its stride and
//!                       the entry all agree with each other
//! ```
//!
//! A block that stopped at `AT_NULL` prints zeros and `M=0x0`, which is how a
//! test tells a real vector from a stub. Everything is written once, because a
//! supervisor call inside a function that returns afterwards is a path this
//! emulator cannot yet resume.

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
    "  mov x19, sp",
    "  sub sp, sp, #224",
    // Seven slots, zeroed: the walk fills the ones it finds.
    "  mov x10, #0",
    "  str x10, [sp, #0]",
    "  str x10, [sp, #8]",
    "  str x10, [sp, #16]",
    "  str x10, [sp, #24]",
    "  str x10, [sp, #32]",
    "  str x10, [sp, #40]",
    "  str x10, [sp, #48]",
    // argc at [sp]; argv is argc+1 words; envp is empty, so the vector starts
    // one word past the null that ends it.
    "  ldr x0, [x19]",
    "  add x1, x19, #8",
    "  add x2, x0, #1",
    "  lsl x2, x2, #3",
    "  add x1, x1, x2",
    "  add x9, x1, #8",
    "walk:",
    "  ldr x2, [x9]",
    "  cbz x2, magic",
    "  ldr x3, [x9, #8]",
    "  cmp x2, #6",
    "  b.eq is_pagesz",
    "  cmp x2, #3",
    "  b.eq is_phdr",
    "  cmp x2, #4",
    "  b.eq is_phent",
    "  cmp x2, #5",
    "  b.eq is_phnum",
    "  cmp x2, #9",
    "  b.eq is_entry",
    "  cmp x2, #25",
    "  b.eq is_random",
    "  b next",
    "is_pagesz:",
    "  str x3, [sp, #0]",
    "  b next",
    "is_phdr:",
    "  str x3, [sp, #8]",
    "  b next",
    "is_phent:",
    "  str x3, [sp, #16]",
    "  b next",
    "is_phnum:",
    "  str x3, [sp, #24]",
    "  b next",
    "is_entry:",
    "  str x3, [sp, #32]",
    "  b next",
    "is_random:",
    "  cbz x3, next",
    "  ldr x3, [x3]",
    "  str x3, [sp, #40]",
    "next:",
    "  add x9, x9, #16",
    "  b walk",
    // The header table AT_PHDR names has to hold a PT_LOAD that covers AT_ENTRY:
    // that is what ties the pointer, the count, the stride and the entry together
    // instead of checking each one against a number written here.
    "magic:",
    "  ldr x4, [sp, #8]",
    "  cbz x4, magic_done",
    "  ldr x5, [sp, #24]",
    "  ldr x6, [sp, #16]",
    "  ldr x7, [sp, #32]",
    "ph_loop:",
    "  cbz x5, magic_done",
    "  ldr w8, [x4]",
    "  cmp w8, #1",
    "  b.ne ph_next",
    "  ldr x9, [x4, #16]",
    "  ldr x10, [x4, #40]",
    "  add x10, x9, x10",
    "  cmp x7, x9",
    "  b.lo ph_next",
    "  cmp x7, x10",
    "  b.hs ph_next",
    "  mov x11, #1",
    "  str x11, [sp, #48]",
    "  b magic_done",
    "ph_next:",
    "  add x4, x4, x6",
    "  sub x5, x5, #1",
    "  b ph_loop",
    "magic_done:",
    // Format the seven slots into one line each: letter, '=', "0x", 16 hex
    // digits, newline, which is 21 bytes a line and 147 for the seven.
    "  mov x20, sp",
    "  add x21, sp, #64",
    "  mov x22, #7",
    "  adrp x23, letters",
    "  add x23, x23, :lo12:letters",
    "format:",
    "  ldrb w24, [x23]",
    "  strb w24, [x21]",
    "  add x23, x23, #1",
    "  add x21, x21, #1",
    "  mov w24, #61",
    "  strb w24, [x21]",
    "  mov w24, #48",
    "  strb w24, [x21, #1]",
    "  mov w24, #120",
    "  strb w24, [x21, #2]",
    "  add x21, x21, #3",
    "  ldr x25, [x20]",
    "  add x20, x20, #8",
    "  mov x26, #16",
    "hex:",
    "  lsr x27, x25, #60",
    "  cmp x27, #10",
    "  b.lo digit",
    "  add x27, x27, #87",
    "  b store",
    "digit:",
    "  add x27, x27, #48",
    "store:",
    "  strb w27, [x21]",
    "  lsl x25, x25, #4",
    "  add x21, x21, #1",
    "  subs x26, x26, #1",
    "  b.ne hex",
    "  mov w24, #10",
    "  strb w24, [x21]",
    "  add x21, x21, #1",
    "  subs x22, x22, #1",
    "  b.ne format",
    "  mov x0, #1",
    "  add x1, sp, #64",
    "  mov x2, #147",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  mov x8, #{nr_exit}",
    "  mov x0, #0",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "letters:",
    ".ascii \"ZPHNERM\"",
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
