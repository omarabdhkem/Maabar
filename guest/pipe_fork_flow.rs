//! Guest fixture 53: a parent and a child moving more than a pipe holds.
//!
//! The shape of `cat big.txt | wc -c`, and the acceptance test for milestone 17: the
//! parent forks, the child writes 128 KiB into the pipe, the parent reads it and counts
//! the bytes. A pipe holds 64 KiB (`PIPE_CAPACITY`), so the child cannot finish before
//! the parent has drained at least half of it - the two processes have to make progress
//! alongside each other, which is the one thing this engine does not do yet.
//!
//! **Today this fixture fails, and it fails rather than hangs.** Both loops are bounded:
//! a process that is answered `EAGAIN` more than `TURNS` times gives up. A deadlock in a
//! test binary stops the run instead of failing it, which is the defect the leak test was
//! rewritten to avoid, so the bound is the point rather than a detail.
//!
//! The parent reports three numbers on standard output, eight bytes each, little-endian,
//! so the test can say what happened rather than only that something did:
//!
//! 1. the bytes it read,
//! 2. the turns it was answered `EAGAIN` before it stopped reading,
//! 3. the status the child exited with (`wait4`'s status word).
//!
//! Exit status: 0 when all 131072 bytes arrived and the child exited 0; 3 when the pipe
//! could not be made; 4 when the fork was refused; 5 when the parent gave up after
//! `TURNS` turns; 6 when a read failed for a reason that was not `EAGAIN`; 7 when the
//! bytes were short; 8 when the report could not be written.
//!
//! The child exits 0 when its 128 KiB went in, 5 when it gave up after `TURNS` turns, 6
//! when a write failed for a reason that was not `EAGAIN`, and 7 when it wrote short.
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
    // pipe2(fds, 0)
    "  adrp x0, fds",
    "  add x0, x0, :lo12:fds",
    "  mov x1, #0",
    "  mov x8, #{nr_pipe2}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail_pipe",
    // clone(SIGCHLD, 0, 0, 0, 0): the child comes back with 0 in X0
    "  mov x0, #17",
    "  mov x1, #0",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_clone}",
    "  svc #0",
    "  cbz x0, child",
    "  b parent",
    // ---- the child: write 128 KiB, retrying while the pipe is full ----
    "child:",
    // close(fds[0]): the child has no reader
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9]",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  mov x19, #0", // bytes written
    "  mov x20, #0", // turns answered EAGAIN
    "child_write:",
    "  mov x9, #0x20000", // 131072
    "  cmp x19, x9",
    "  b.hs child_done",
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9, #4]",
    "  adrp x1, chunk",
    "  add x1, x1, :lo12:chunk",
    "  mov x2, #0x2000", // 8192
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmn x0, #11", // EAGAIN: the pipe is full and nobody has drained it
    "  b.ne child_wrote",
    "  add x20, x20, #1",
    "  mov x9, #2000",
    "  cmp x20, x9",
    "  b.hs fail_child_turns",
    "  b child_write",
    "child_wrote:",
    "  cmp x0, #0",
    "  b.le fail_child_write",
    "  add x19, x19, x0",
    "  b child_write",
    "child_done:",
    // close(fds[1]) so the parent's read ends with an end of file
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9, #4]",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  mov x0, #0",
    "  b done",
    // ---- the parent: read it all, bounded, then report ----
    "parent:",
    // close(fds[1]): the parent has no writer, so an empty pipe with a dead child is
    // an end of file rather than a wait
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9, #4]",
    "  mov x8, #{nr_close}",
    "  svc #0",
    "  mov x19, #0", // bytes read
    "  mov x20, #0", // turns answered EAGAIN
    "parent_read:",
    "  mov x9, #0x20000",
    "  cmp x19, x9",
    "  b.hs parent_done",
    "  adrp x9, fds",
    "  add x9, x9, :lo12:fds",
    "  ldr w0, [x9]",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #0x2000",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmn x0, #11",
    "  b.ne parent_read_some",
    "  add x20, x20, #1",
    "  mov x9, #2000",
    "  cmp x20, x9",
    "  b.hs fail_parent_turns",
    "  b parent_read",
    "parent_read_some:",
    "  cmp x0, #0",
    "  b.lt fail_parent_read",
    "  b.eq parent_done", // end of file: the child is gone and the pipe is empty
    "  add x19, x19, x0",
    "  b parent_read",
    "parent_done:",
    // wait4(-1, &status, 0, 0): the child's status word goes into the report
    "  mov x0, #-1",
    "  adrp x1, status",
    "  add x1, x1, :lo12:status",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_wait4}",
    "  svc #0",
    // write(1, &report, 24): the bytes read, the turns, the child's status
    "  adrp x9, report",
    "  add x9, x9, :lo12:report",
    "  str x19, [x9]",
    "  str x20, [x9, #8]",
    "  adrp x10, status",
    "  add x10, x10, :lo12:status",
    "  ldr w10, [x10]",
    "  str x10, [x9, #16]",
    "  mov x0, #1",
    "  mov x1, x9",
    "  mov x2, #24",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #24",
    "  b.ne fail_report",
    // The status decides: the child's 0 and every byte present is a pass.
    "  mov x9, #0x20000",
    "  cmp x19, x9",
    "  b.ne fail_short",
    "  adrp x10, status",
    "  add x10, x10, :lo12:status",
    "  ldr w10, [x10]",
    "  cbnz w10, fail_child_status",
    "  mov x0, #0",
    "  b done",
    "fail_pipe:",
    "  mov x0, #3",
    "  b done",
    "fail_fork:",
    "  mov x0, #4",
    "  b done",
    "fail_parent_turns:",
    "  mov x0, #5",
    "  b done",
    "fail_child_turns:",
    "  mov x0, #5",
    "  b done",
    "fail_parent_read:",
    "  mov x0, #6",
    "  b done",
    "fail_child_write:",
    "  mov x0, #6",
    "  b done",
    "fail_short:",
    "  mov x0, #7",
    "  b done",
    "fail_child_status:",
    "  mov x0, #7",
    "  b done",
    "fail_report:",
    "  mov x0, #8",
    "  b done",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".data",
    ".p2align 3",
    "fds:",
    ".zero 8",
    "status:",
    ".zero 4",
    ".p2align 3",
    "report:",
    ".zero 24",
    "buffer:",
    ".zero 8192",
    "chunk:",
    ".zero 8192",
    nr_pipe2 = const abi::syscall::SYS_PIPE2,
    nr_clone = const abi::syscall::SYS_CLONE,
    nr_close = const abi::syscall::SYS_CLOSE,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_read = const abi::syscall::SYS_READ,
    nr_wait4 = const abi::syscall::SYS_WAIT4,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
