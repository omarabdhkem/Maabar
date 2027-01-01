//! Guest fixture 52: a socket whose other end is the host.
//!
//! The guest reads a port from the file `port` under the root it was given, parses
//! it as a decimal number, connects to `127.0.0.1:port`, writes `ping\n`, reads the
//! echo and writes it to standard output. The port comes from a file because a run
//! started here has no `argv` to carry it: `argv` is `["maabar"]` for an image the
//! emulator starts, and only an `exec` can add words to it.
//!
//! The read retries on `EAGAIN`, which is what a guest that expects to block has to
//! do in this engine: the echo comes back on the host's schedule, and a read that
//! would have waited answers `EAGAIN` instead of waiting.
//!
//! The connect is the non-blocking protocol, because that is what the engine's
//! `connect` is: it answers `EINPROGRESS` rather than waiting for the handshake, the
//! guest polls for `POLLOUT`, and then asks `getsockopt(SO_ERROR)` how it ended. A
//! program that expects a waiting connect would treat `EINPROGRESS` as a failure.
//!
//! Exit status: 0 when the echo came back, 3 when the port file could not be opened,
//! 4 when it could not be read, 5 when the socket was not made, 6 when the connect
//! was refused, 7 when the write was short, 8 when the read gave up after twenty thousand
//! EAGAINs or was short, 9 when the output write failed, 10 when a pending connect never
//! settled or `SO_ERROR` could not be asked.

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
    // The port: openat(AT_FDCWD, "port", O_RDONLY, 0), read it, parse the digits.
    "  mov x0, #-100",
    "  adrp x1, path",
    "  add x1, x1, :lo12:path",
    "  mov x2, #0",
    "  mov x3, #0",
    "  mov x8, #{nr_openat}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail3",
    "  mov x19, x0",
    "  mov x0, x19",
    "  adrp x1, digits",
    "  add x1, x1, :lo12:digits",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.le fail4",
    "  mov x9, x0",
    // x21 = the port, built one digit at a time.
    "  adrp x1, digits",
    "  add x1, x1, :lo12:digits",
    "  mov x21, #0",
    "  mov x10, #0",
    "parse:",
    "  cmp x10, x9",
    "  b.hs parsed",
    "  ldrb w3, [x1, x10]",
    "  sub w3, w3, #48",
    "  cmp w3, #9",
    "  b.hi parsed",
    "  mov x4, #10",
    "  madd x21, x21, x4, x3",
    "  add x10, x10, #1",
    "  b parse",
    "parsed:",
    // socket(AF_INET, SOCK_STREAM, 0)
    "  mov x0, #2",
    "  mov x1, #1",
    "  mov x2, #0",
    "  mov x8, #{nr_socket}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail5",
    "  mov x19, x0",
    // The sockaddr_in: family in host order, port in network order, 127.0.0.1.
    "  adrp x0, address",
    "  add x0, x0, :lo12:address",
    "  mov w1, #2",
    "  strh w1, [x0]",
    "  rev16 w2, w21",
    "  strh w2, [x0, #2]",
    "  mov w3, #127",
    "  strb w3, [x0, #4]",
    "  mov w3, #1",
    "  strb w3, [x0, #7]",
    // connect(fd, &address, 16)
    "  mov x0, x19",
    "  adrp x1, address",
    "  add x1, x1, :lo12:address",
    "  mov x2, #16",
    "  mov x8, #{nr_connect}",
    "  svc #0",
    // A non-blocking connect answers 0 when the handshake finished at once and
    // -EINPROGRESS when it is still going; the outcome arrives through SO_ERROR
    // after a poll says the socket is writable.
    "  cbz x0, connected",
    "  cmp x0, #-115",
    "  b.ne fail6",
    "  mov x23, #0",
    "wait:",
    "  adrp x0, pollfd",
    "  add x0, x0, :lo12:pollfd",
    "  str w19, [x0]",
    "  mov w1, #4",
    "  strh w1, [x0, #4]",
    "  mov w1, #0",
    "  strh w1, [x0, #6]",
    "  adrp x2, timeout",
    "  add x2, x2, :lo12:timeout",
    "  mov x5, #1",
    "  str x5, [x2]",
    "  mov x5, #0",
    "  str x5, [x2, #8]",
    "  mov x1, #1",
    "  mov x3, #0",
    "  mov x4, #0",
    "  mov x8, #{nr_ppoll}",
    "  svc #0",
    "  cmp x0, #0",
    "  b.gt settled",
    "  b.lt fail10",
    "  add x23, x23, #1",
    "  mov x5, #20",
    "  cmp x23, x5",
    "  b.hs fail10",
    "  b wait",
    "settled:",
    // getsockopt(fd, SOL_SOCKET, SO_ERROR, &error, &length): zero means the
    // connection is up, anything else is the error that ended it.
    "  mov x0, x19",
    "  mov x1, #1",
    "  mov x2, #4",
    "  adrp x3, error",
    "  add x3, x3, :lo12:error",
    "  adrp x4, length",
    "  add x4, x4, :lo12:length",
    "  mov x8, #{nr_getsockopt}",
    "  svc #0",
    "  cbnz x0, fail10",
    "  adrp x5, error",
    "  add x5, x5, :lo12:error",
    "  ldr w5, [x5]",
    "  cbnz w5, fail6",
    "connected:",
    // write(fd, "ping\n", 5)
    "  mov x0, x19",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #5",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, #5",
    "  b.ne fail7",
    // read(fd, buffer, 16), retrying while the answer is EAGAIN (-11)
    "  mov x22, #0",
    "retry:",
    "  mov x0, x19",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, #16",
    "  mov x8, #{nr_read}",
    "  svc #0",
    "  cmp x0, #-11",
    "  b.ne got",
    "  add x22, x22, #1",
    "  mov x5, #20000",
    "  cmp x22, x5",
    "  b.hs fail8",
    "  b retry",
    "got:",
    "  cmp x0, #5",
    "  b.ne fail8",
    "  mov x20, x0",
    // write(1, buffer, n)
    "  mov x0, #1",
    "  adrp x1, buffer",
    "  add x1, x1, :lo12:buffer",
    "  mov x2, x20",
    "  mov x8, #{nr_write}",
    "  svc #0",
    "  cmp x0, x20",
    "  b.ne fail9",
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
    "  b done",
    "done:",
    "  mov x8, #{nr_exit}",
    "  svc #0",
    ".size _start, . - _start",
    ".section .rodata",
    "path:",
    ".asciz \"port\"",
    "message:",
    ".ascii \"ping\\n\"",
    ".data",
    ".p2align 3",
    "digits:",
    ".zero 16",
    "address:",
    ".zero 16",
    "buffer:",
    ".zero 16",
    "pollfd:",
    ".zero 8",
    "timeout:",
    ".zero 16",
    "error:",
    ".zero 4",
    "length:",
    ".word 4",
    nr_openat = const abi::syscall::SYS_OPENAT,
    nr_read = const abi::syscall::SYS_READ,
    nr_socket = const abi::syscall::SYS_SOCKET,
    nr_connect = const abi::syscall::SYS_CONNECT,
    nr_ppoll = const abi::syscall::SYS_PPOLL,
    nr_getsockopt = const abi::syscall::SYS_GETSOCKOPT,
    nr_write = const abi::syscall::SYS_WRITE,
    nr_exit = const abi::syscall::SYS_EXIT,
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
