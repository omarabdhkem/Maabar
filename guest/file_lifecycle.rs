//! Guest fixture 39: a program that makes a mess and cleans it up.
//!
//! mkdir, chdir, getcwd, create a file with a relative path, write to it, rename
//! it, read it back under its new name, unlink it, chdir back to the root and
//! rmdir the directory. Every step checks its own answer, so a run that exits 0
//! has done all of them and left the root as it found it - which is what makes a
//! test that runs twice possible.
//!
//! Exit status: 0 when everything worked, and 3 to 10 for the first step that did
//! not, in the order the steps run.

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
    // mkdirat(AT_FDCWD, "work", 0o755)
    "  mov x0, #-100",
    "  adrp x1, dir_name",
    "  add x1, x1, :lo12:dir_name",
    "  mov x2, #0755",
    "  mov x8, #{nr_mkdirat}",
    "  svc #0",
    "  cbnz x0, fail3",
    // chdir("/work")
    "  adrp x0, dir_path",
    "  add x0, x0, :lo12:dir_path",
    "  mov x8, #{nr_chdir}",
    "  svc #0",
    "  cbnz x0, fail4",
    // getcwd(buffer, 64) is "/work"
    "  adrp x0, cwd",
    "  add x0, x0, :lo12:cwd",
    "  mov x1, #64",
    "  mov x8, #{nr_getcwd}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le fail5",
    "  adrp x1, cwd",
    "  add x1, x1, :lo12:cwd",
    "  ldr w3, [x1]",
    "  movz w4, #0x772f",
    "  movk w4, #0x726f, lsl #16",
    "  cmp w3, w4",
    "  b.ne fail5",
    "  ldrb w3, [x1, #4]",
    "  cmp w3, #0x6b",
    "  b.ne fail5",
    // openat("data.txt", O_CREAT|O_WRONLY, 0o644)
    "  mov x0, #-100",
    "  adrp x1, file_name",
    "  add x1, x1, :lo12:file_name",
    "  mov x2, #{create_write}",
    "  mov x3, #0644",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail6",
    "  mov x19, x0",
    // write(fd, "x", 1)
    "  mov x0, x19",
    "  adrp x1, one_byte",
    "  add x1, x1, :lo12:one_byte",
    "  mov x2, #1",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail6",
    // close(fd)
    "  mov x0, x19",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  cbnz x0, fail6",
    // renameat(AT_FDCWD, "data.txt", AT_FDCWD, "renamed.txt")
    "  mov x0, #-100",
    "  adrp x1, file_name",
    "  add x1, x1, :lo12:file_name",
    "  mov x2, #-100",
    "  adrp x3, renamed",
    "  add x3, x3, :lo12:renamed",
    "  mov x8, #{nr_renameat}",
    "  svc #0",
    "  cbnz x0, fail7",
    // openat("renamed.txt", O_RDONLY)
    "  mov x0, #-100",
    "  adrp x1, renamed",
    "  add x1, x1, :lo12:renamed",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail8",
    "  mov x19, x0",
    // read(fd, cwd, 1) is the byte that was written
    "  mov x0, x19",
    "  adrp x1, cwd",
    "  add x1, x1, :lo12:cwd",
    "  mov x2, #1",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #1",
    "  b.ne fail8",
    "  adrp x1, cwd",
    "  add x1, x1, :lo12:cwd",
    "  ldrb w3, [x1]",
    "  cmp w3, #0x78",
    "  b.ne fail8",
    // unlinkat(AT_FDCWD, "renamed.txt", 0)
    "  mov x0, #-100",
    "  adrp x1, renamed",
    "  add x1, x1, :lo12:renamed",
    "  mov x2, #0",
    "  mov x8, #{nr_unlinkat}",
    "  svc #0",
    "  cbnz x0, fail9",
    // chdir("/")
    "  adrp x0, root_path",
    "  add x0, x0, :lo12:root_path",
    "  mov x8, #{nr_chdir}",
    "  svc #0",
    "  cbnz x0, fail10",
    // unlinkat(AT_FDCWD, "/work", AT_REMOVEDIR)
    "  mov x0, #-100",
    "  adrp x1, dir_path",
    "  add x1, x1, :lo12:dir_path",
    "  mov x2, #0x200",
    "  mov x8, #{nr_unlinkat}",
    "  svc #0",
    "  cbnz x0, fail10",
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
    "  b done",
    "fail10:",
    "  mov x0, #10",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "dir_name:",
    ".asciz \"work\"",
    "dir_path:",
    ".asciz \"/work\"",
    "file_name:",
    ".asciz \"data.txt\"",
    "renamed:",
    ".asciz \"renamed.txt\"",
    "root_path:",
    ".asciz \"/\"",
    "one_byte:",
    ".ascii \"x\"",
    ".data",
    ".p2align 3",
    "cwd:",
    ".zero 64",
    create_write = const CREATE_WRITE,
    nr_mkdirat = const abi::syscall::SYS_MKDIRAT,
    nr_chdir = const abi::syscall::SYS_CHDIR,
    nr_getcwd = const abi::syscall::SYS_GETCWD,
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_renameat = const abi::syscall::SYS_RENAMEAT,
    nr_read = const abi::syscall::SYS_READ,
    nr_unlinkat = const abi::syscall::SYS_UNLINKAT,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
