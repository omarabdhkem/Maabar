//! Guest fixture 41: a relative path, a `..` that steps up, and a `..` that stops.
//!
//! mkdir `/a`, mkdir `/a/b`, chdir into `/a/b`, create `../data.txt` - which is
//! `/a/data.txt`, because `..` steps up one component - write to it, close it,
//! chdir back to `/`, read `a/data.txt` and print it. Then ask for `../data.txt`
//! from the root, which is `/data.txt` because nothing is above the root to step
//! to, and must not be the `/a/data.txt` that was just made.
//!
//! Exit status: 0 when all of it held, 3 to 9 for the first step that did not.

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

/// `O_WRONLY|O_CREAT`: open for writing, making the file if it is not there.
const CREATE_WRITE: u64 = abi::O_WRONLY | abi::O_CREAT;

global_asm!(
    ".text",
    ".p2align 2",
    ".global _start",
    ".type _start, %function",
    "_start:",
    // mkdirat("/a"), mkdirat("/a/b")
    "  mov x0, #-100",
    "  adrp x1, dir_a",
    "  add x1, x1, :lo12:dir_a",
    "  mov x2, #0755",
    "  mov x8, #{nr_mkdirat}",
    "  svc #0",
    "  cbnz x0, fail3",
    "  mov x0, #-100",
    "  adrp x1, dir_ab",
    "  add x1, x1, :lo12:dir_ab",
    "  mov x2, #0755",
    "  mov x8, #{nr_mkdirat}",
    "  svc #0",
    "  cbnz x0, fail3",
    // chdir("/a/b")
    "  adrp x0, dir_ab",
    "  add x0, x0, :lo12:dir_ab",
    "  mov x8, #{nr_chdir}",
    "  svc #0",
    "  cbnz x0, fail4",
    // openat("../data.txt", O_CREAT|O_WRONLY, 0644): from /a/b that is /a/data.txt
    "  mov x0, #-100",
    "  adrp x1, up_name",
    "  add x1, x1, :lo12:up_name",
    "  mov x2, #{create_write}",
    "  mov x3, #0644",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail5",
    "  mov x19, x0",
    "  mov x0, x19",
    "  adrp x1, payload",
    "  add x1, x1, :lo12:payload",
    "  mov x2, #3",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #3",
    "  b.ne fail6",
    "  mov x0, x19",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail6",
    // chdir("/") and open "a/data.txt"
    "  adrp x0, root_path",
    "  add x0, x0, :lo12:root_path",
    "  mov x8, #{nr_chdir}",
    "  svc #0",
    "  cbnz x0, fail7",
    "  mov x0, #-100",
    "  adrp x1, from_root",
    "  add x1, x1, :lo12:from_root",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail7",
    "  mov x19, x0",
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #8",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #3",
    "  b.ne fail8",
    "  mov x20, x0",
    // write(1, buffer, 3)
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, x20",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, x20",
    "  b.ne fail9",
    // And "../data.txt" from the root is /data.txt, which nothing made: it must
    // not open the file under /a.
    "  mov x0, #-100",
    "  adrp x1, up_name",
    "  add x1, x1, :lo12:up_name",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.ge fail9",
    "  mov x0, #0",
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
    "  b done",
    "fail7:",
    "  mov x0, #7",
    "  b done",
    "fail8:",
    "  mov x0, #8",
    "  b done",
    "fail9:",
    "  mov x0, #9",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "dir_a:",
    ".asciz \"/a\"",
    "dir_ab:",
    ".asciz \"/a/b\"",
    "root_path:",
    ".asciz \"/\"",
    "up_name:",
    ".asciz \"../data.txt\"",
    "from_root:",
    ".asciz \"a/data.txt\"",
    "payload:",
    ".ascii \"ok\\n\"",
    ".data",
    ".p2align 3",
    "buffer:",
    ".zero 8",
    create_write = const CREATE_WRITE,
    nr_mkdirat = const abi::syscall::SYS_MKDIRAT,
    nr_chdir = const abi::syscall::SYS_CHDIR,
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_read = const abi::syscall::SYS_READ,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
