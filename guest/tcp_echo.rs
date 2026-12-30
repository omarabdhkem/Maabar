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
//! Exit status: 0 when the echo came back, 3 when the port file could not be opened,
//! 4 when it could not be read, 5 when the socket was not made, 6 when the connect
//! was refused, 7 when the write was short, 8 when the read gave up after twenty thousand
//! EAGAINs or was short, 9 when the output write failed.

#![no_std]
#![no_main]

use core::arch::global_asm;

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
    "  mov x8, #56",
    "  svc #0",
    "  cmp x0, #0",
    "  b.lt fail3",
    "  mov x19, x0",
    "  mov x0, x19",
    "  adrp x1, digits",
    "  add x1, x1, :lo12:digits",
    "  mov x2, #16",
    "  mov x8, #63",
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
    "  mov x8, #198",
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
    "  mov x8, #203",
    "  svc #0",
    "  cbnz x0, fail6",
    // write(fd, "ping\n", 5)
    "  mov x0, x19",
    "  adrp x1, message",
    "  add x1, x1, :lo12:message",
    "  mov x2, #5",
    "  mov x8, #64",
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
    "  mov x8, #63",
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
    "  mov x8, #64",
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
    "done:",
    "  mov x8, #93",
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
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
