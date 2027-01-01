# Milestone 12: pipes, and what a descriptor names

**Decided and built 29 December 2026, engine `ab148b0`.**

A pipe is the first object in this emulator that is not a host handle, and the first that two
descriptors can name at once. That makes it the place where the descriptor model shows what it
assumed, so the assumption is written down before the code.

## The decision

**A descriptor is a tag; the object lives in a table the process owns.**

`Stream` is a small `Copy` value - `Input`, `Output`, `Error`, `Null`, `File(index)`, `Dir(index)`,
`Pipe { index, end }` - and the things it names live in vectors on `Process`: `files`, `dirs`,
`pipes`. The descriptor table is a `Vec<Option<Stream>>`.

The file model already worked this way, and it is why a pipe costs almost nothing: one pipe is one
`Pipe` with a buffer and two counters, and the two descriptors are two tags that name it with
different ends. The alternative - a descriptor that owns its object - would have made `Stream`
neither `Copy` nor cheap to compare, and would have made "two descriptors on one object" a special
case instead of the ordinary one it has to be for pipes, sockets and the terminal.

The end belongs to the descriptor and not to the pipe, because that is what makes `read` and `write`
on the two ends different calls on the same bytes.

## What follows from it, and what it costs

- **A pipe has two ends and one life.** Closing a descriptor decrements the end it named. The last
  writer closed turns an empty read into end of file; the last reader closed makes a write `EPIPE`;
  the last end closed anywhere takes the buffer with it.
- **`EPIPE` is not a signal.** A kernel raises `SIGPIPE` and returns `EPIPE` when it is ignored. This
  emulator delivers no signals, so the errno is the whole answer, and that is stated rather than
  implied.
- **A read that would wait answers `EAGAIN`.** This emulator runs one thread; there is nobody to wake
  it, so blocking would hang the run. `EAGAIN` is the only answer that is not a lie about the bytes
  (a zero-length read) or about the end (a false end of file). A program that polls gets progress; a
  program that blocks forever on a pipe read is a program this emulator cannot serve, and it says so
  instead of pretending.
- **A write past 64 KiB answers `EAGAIN` for the same reason.** A kernel waits for a reader; there is
  no other reader to wait for here.

## What it forecloses, and what it opens

It forecloses nothing that matters: a socket is another object in the same table with a different
kind of state, and a terminal is the same. What it opens is the pattern for both - an object with
two ends, a counter of who holds each, and answers that say what the emulator can and cannot do
rather than what a kernel would do if it had more than one thread.

## What is built

`pipe2(fds, flags)` makes a pipe and writes its read end and write end into the guest's array;
`read`, `write`, `writev`, `close`, `fstat`, `fcntl` and `ppoll` answer for both ends. `O_CLOEXEC`
and `O_NONBLOCK` are accepted and ignored, the first because nothing is inherited, the second because
every read that would block already answers `EAGAIN`.

`guest/pipe_round_trip.rs` is the end-to-end shape: pipe2, write six bytes, close the writer, read
them back, write them to standard output, close the reader - 45 steps, 7 calls, exit 0, six bytes out.
The close before the read is deliberate: with the writer still open an empty read answers `EAGAIN`,
so a fixture that read first would be testing the wrong path.

The unit tests are the ones that matter here, because they can say what a run cannot: a pipe carries
two bytes from one descriptor to the other and they arrive as written; a read on an empty pipe with a
writer open is `EAGAIN`; closing the writer turns it into end of file; closing the reader turns a
write into `EPIPE`; the wrong end is `EBADF`, which is a different answer; and the last end closed
takes the pipe with it.

## Blocking is a divergence, and it is a test

"No blocking semantics" is not a line in a list of things not built: it is a difference in behaviour a
program will meet. A kernel makes a read on an empty pipe with a writer open wait; this emulator
returns `EAGAIN`, so a guest that expects to block gets a call that returns, and one that treats
`EAGAIN` as an error fails in a way that looks like its own bug.

That is the failure shape this project exists to avoid, so it is a test:
`a_read_that_would_block_answers_eagain_and_that_is_a_divergence` in `maabar_core::syscall` asserts
the `EAGAIN` on an empty pipe with a writer open and the `EAGAIN` on a write into a full one. When the
emulator grows a second thread or a real wait, that test fails and has to be deleted on purpose,
which is the same shape as the snapshot listing's test.

## Not claimed

- `fcntl(F_GETPIPE_SZ)` answers the buffer's real size, `PIPE_CAPACITY`. `fcntl(F_SETPIPE_SZ)` does
  not resize anything: a guest that asks gets a stop that names the command, because answering with a
  size the buffer does not have would be a lie it would act on.
- `splice`, `tee` and `vmsplice` are refused by name, as is everything else outside the table.
- No blocking semantics of any kind, which is a divergence with a test rather than a line here: see
  the section above. There is no wake-up, because there is no second thread to do the waking.
- A pipe cannot cross an `exec`, because nothing here can.
