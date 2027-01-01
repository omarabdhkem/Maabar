# Milestone 16: sockets, planned

The engine can run a program that reads a file, writes to a pipe, forks, waits and execs. What it
cannot do is let one talk to anything outside the run. This milestone adds the stream socket: a
descriptor whose other end is not in this process.

## Read this first: four limits, and none of them is a bug to be found later

**Nothing here blocks, and that includes `connect`.** Every call in this engine completes or
refuses, and a socket call that would have waited answers `EAGAIN` instead. Until step 5 the exception
was `connect`: `std` has no non-blocking connect, so it asked the host and waited at most
`CONNECT_TIMEOUT` - 200 milliseconds - and answered `ETIMEDOUT`. That was a bounded wait rather than a
hang, but it was the one call whose duration depended on the network and the number was a guess, and
off loopback it could report a reachable host as down.

Step 5 removed the guess, and this paragraph is kept for why it had to go. `connect` now makes the
socket non-blocking, answers the guest `0` when the handshake finished at once and `-EINPROGRESS` when
it is still going, and the outcome arrives through `getsockopt(SO_ERROR)` after a poll reports
writable - which is what every program that does a non-blocking connect already does. `CONNECT_TIMEOUT`
is deleted, not left as a fallback. The cost is the first hand-written FFI in the core: `socket`,
`connect`, `poll` and `getsockopt` in `crates/maabar-core/src/host.rs`.

A guest that expects `read` on a socket to sit there until data arrives will get `EAGAIN` and has to
cope. That is the decision this plan makes, argued below, and it is the limit that decides which
programs can run: one that polls and retries works, one that assumes blocking does not.

**Streams only.** `SOCK_STREAM` in `AF_UNIX` and `AF_INET`/`AF_INET6`. `SOCK_DGRAM` is refused by name
rather than approximated: a datagram socket has message boundaries this descriptor model has nowhere to
put, and a half-built UDP is worse than none.

**A socket reaches whatever the host can reach, and that is not a sandbox.** The sentence now lives at
the top of `docs/STATE.md`, because it stopped being a note in a plan the moment the host handle
landed: this is the first thing in the emulator that leaves the directory the run was given.

The default is that sockets are allowed, because a user-mode emulator that cannot run a networked
program is missing the point of the exercise. Step 4 adds a switch that refuses `socket` by name, so a
run that should not have the network can be told not to: a capability that leaves the run's directory
should be one the owner can turn off without editing code. The switch is the escape hatch, not the
posture.

**A host handle belongs to the run, and the run's end closes it.** Every other object in this engine is
the engine's own; a socket in step 2 is the host's, and an object the host owns outlives the run unless
something closes it. What closes it is the same thing that closes every other object here: the socket
lives in `Objects`, `Objects` lives in the `Process`, and the `Process` is dropped when the run returns
its report - at which point the handle's own drop closes the host descriptor. So a guest that exits
with a socket open leaves nothing behind: no leaked descriptor in the emulator, and none in the host
either, because the run's process object is the only thing that held it. What it does leave behind is
whatever it already sent, which is the host's business and not something this engine can take back.

**One process at a time.** `fork` runs the child to its exit before the parent continues, so two
processes in one run cannot talk to each other over a socket: the child has finished before the parent
reaches its `recv`. Tests that need a peer use the host as the peer - a listener in the test process -
not a second guest.

## What is already there

- `Stream` is the descriptor tag, and the objects behind it live in `Objects` in one place, shared by a
  fork through `Rc<RefCell<..>>`. A socket is one more entry in that table and one more variant.
- `EAGAIN` is already the emulator's answer to "a kernel would have waited": a full pipe answers it, and
  so does a read of a pipe with no writer left to fill it. `docs/MILESTONE-12.md` argued it for pipes.
- `ppoll` already reports readiness from the objects this process holds rather than from a guess, and it
  already honours a finite timeout by waiting it out on the host.
- `layout.rs` is where a guest structure's field offsets live, so `sockaddr_in` and friends belong there
  rather than as numbers in the middle of a call.

## The two questions, decided here rather than in the code

**What a socket is when no kernel holds the other end.** There are two answers, and the difference is
who owns the buffer:

- An `AF_UNIX` pair made by `socketpair` has both ends inside the run, so the engine owns the buffer:
  two queues in `Objects`, a duplex `Pipe` in everything but name. Nothing about it is the host's, its
  readiness is exact, and it never answers `EAGAIN`. This is the step that proves the descriptor model
  before the host is involved at all.
- An `AF_INET` stream is a host handle. The bytes sit in the host kernel's buffer, the emulator owns the
  handle and never a copy of the data, and every call is a translation of one host call. `std` gives no
  unbound socket, so `socket()` returns a descriptor that owns only its own declaration - family, kind,
  the options set on it - and the host handle appears at `bind` (a listener) or at `connect` (a stream).
  That is why a socket descriptor can exist before there is anything for it to point at, and it is the
  one place this model differs from the file model, where `open` is what creates the object.

When the host's call would block - `accept` with no pending connection, `connect` still in progress,
`recv` with an empty buffer - the call returns `EAGAIN` and the engine carries on. The emulator never
waits on the host, because waiting stops the only thread there is.

**The blocking question.** The alternative is to let the host call block: `recv` on a blocking socket
would sit until data arrived, and a guest that expects that would work unchanged. It is rejected for
two reasons. The engine's whole shape is that a call answers; a call that can take unbounded wall-clock
time makes every run's duration a property of the network, and makes a test that hangs look like a test
that is slow. And the run has no way to interrupt a blocked call - there is no signal, no timer, no
second thread - so a peer that never speaks would hang the run with no report at all.

What a guest that expects to block sees instead: `EAGAIN` from the call, and a `ppoll` that reports the
truth so the pattern `poll for POLLIN, then read` makes progress. For `AF_INET` readiness is measured
with `TcpStream::peek`, which is stable and does not consume; for an `AF_UNIX` pair it is the buffer's
own length. `POLLOUT` on a connected stream is a claim rather than a measurement - it says the last send
did not fill the buffer - and that is written down here so nobody later reads it as a guarantee.

Widening this later means a scheduler or a bounded wait, and both are their own milestone. This one
does not pretend to have them.

## The steps, in the order I would take them

1. **The tag and the pair.** `Stream::Socket(usize)`, a `Socket` in `Objects`, `socketpair(199)` for
   `AF_UNIX`/`SOCK_STREAM`, and `read`, `write`, `close`, `dup`, `fstat` and a fork all behaving on it.
   `fstat` says `S_IFSOCK`. Pure addition: everything green today stays green.
2. **The host handle.** `socket(198)`, `bind(200)`, `listen(201)`, `accept(202)`, `connect(203)`,
   `sendto(206)`, `recvfrom(207)`, `getsockname(204)`, `getpeername(205)`, `shutdown(210)`, with
   `sockaddr_in` and `sockaddr_in6` in `layout.rs`. The test is a guest that connects to a listener the
   test process opened on loopback, sends a line, reads the echo, and exits with the byte count.
3. **Readiness, and the retry loop.** `ppoll` reports `POLLIN`, `POLLOUT`, `POLLHUP` and `POLLERR` for
   both kinds of socket, and a fixture proves the pattern the limit asks for: poll, then read, then
   poll again, with `EAGAIN` from a bare read being the thing that would make it loop for ever if
   readiness were wrong.
4. **The edges, named.** `SOCK_DGRAM` and `sendmsg`/`recvmsg` refused by name; `setsockopt` for
   `SO_REUSEADDR` accepted and ignored, anything else refused with the option number in the report;
   `accept4` with flags; a second `connect` on a connected socket (`EISCONN`); `close` on a socket with
   unread data; a peer that closes (read is end of file, write is `EPIPE`); and `getsockopt` answering
   only what it can answer.
5. **`connect` without the wait.** A raw socket opened through a hand-written `extern "C"`, `connect`
   answering `EINPROGRESS`, and the guest polling for writability the way a non-blocking connect
   expects. This is the step that makes `connect` honest with the rest of the engine: it removes
   `CONNECT_TIMEOUT` and the false negative it can produce, at the cost of the first hand-written FFI
   in the core - `socket`, `connect` and a poll - and a `SocketAddr` that is built from bytes this
   engine lays out rather than from `std`. It is written down here so nobody rediscovers it as a
   surprise in the middle of the number map.

## Step 5, landed at `790efb9`

The steps above are the plan as it was written. This is what the tree does now.

`connect` makes the stream non-blocking with `SOCK_NONBLOCK` and answers `0` or `-EINPROGRESS`. A
second `connect` on a connected or connecting socket is `EISCONN`. `read` and `write` on a host socket
that is not connected answer `EAGAIN` rather than touching a stream with no peer. `ppoll` reports
`POLLOUT` for a connecting socket only once the handshake has finished - only `POLLOUT`, because an
error bit would be the poll claiming to know how the connect ended, which is what `SO_ERROR` is for.
`getsockopt(SO_ERROR)` answers `0` and promotes the descriptor to connected, or answers `-errno` and
leaves it alone; `SO_REUSEADDR` answers `0`; everything else keeps refusing by level and name.

`EINPROGRESS` is matched by its number and not by `ErrorKind`. The kind for it is `InProgress`, not
`WouldBlock`, so the first version fell through to `EIO` (-5) and two tests failed - the red run that
put the comment at that line.

The three proofs, each with what would have to go wrong for it to fail:

- `a_connect_that_fails_is_reported_through_so_error`: a connect to a port nobody listens on answers
  `-EINPROGRESS`, the poll reports writable within two seconds, and `SO_ERROR` answers
  `-ECONNREFUSED`. It fails if `SO_ERROR` answers zero for a connection that failed - a program
  believes it is connected and every later call fails somewhere else - or if the poll never reports
  writable. Red run recorded: with `SO_ERROR` answering zero, the assertion fails with `left: 0,
  right: -111`.
- The `tcp_echo` fixture now does the protocol itself - connect, `cbz` for immediate success, require
  `-115`, poll `POLLOUT` with a one-second bound and twenty tries, then `SO_ERROR` - because a fixture
  that treats any non-zero connect return as a refusal is exactly the program this shape breaks. It
  went red at exit status 6 before the change, which is that prediction arriving on the first run.
- `a_guest_connects_to_the_host_and_reads_its_echo` is the same connection end to end through a guest:
  a real non-blocking connect, a real poll, a real echo.

Measured at milestone 16: core lib 83 passed; census 190 tests, all in the census; clippy clean with
`-D warnings`; the files suite 14 tests in two filtered halves, `-- guest` 9 passed and
`-- --skip guest` 5 passed, which partition it - 9 plus 5 is 14. The head those numbers were taken
on is not in this repository any more, so they are a figure for that milestone rather than a claim
about this tree.

## Step 5 in detail: the connect that does not wait, and `SO_ERROR` with it

Step 5 replaces `CONNECT_TIMEOUT` - a bounded wait of 200 ms, which is a guess and
can report a reachable host as down - with a connect that answers `EINPROGRESS` and
lets the guest poll. Its definition of done is two calls landing together, and the
second is not optional:

1. **`connect` on a raw socket.** A hand-written `extern "C"` for `socket`,
   `connect` and `poll`, a socket created with `SOCK_NONBLOCK`, a `connect` that
   answers `EINPROGRESS` while the handshake runs, and a `SocketAddr` built from
   bytes this engine lays out rather than from `std`. This is the first FFI in the
   core, which is the whole of its cost.
2. **`getsockopt(SO_ERROR)`.** The moment `connect` can answer `EINPROGRESS`, the
   standard way to finish a non-blocking connect is `getsockopt(SO_ERROR)`: a
   program polls for writability and then asks what happened. Every program that
   does a non-blocking connect calls it. A refusal there turns a working connection
   into a broken one for a reason the program cannot see, so the two land in the same
   step or the step is not done.

Today `getsockopt` refuses every option, and its refusal says why it is temporary:
nothing is reportable because `connect` is a bounded wait. The refusal is correct
now and would be a defect the moment part 1 lands.

`SO_ERROR` answers 0 for a connection that completed and the pending error for one
that failed, clearing it as it reports it, which is what a kernel does. `SO_REUSEADDR`
answers what was set. Everything else keeps refusing by level and name.

## What would make this the wrong plan

If the run model grew a scheduler - two processes actually interleaved - the blocking answer would be
wrong and the milestone would be built twice: with a scheduler, a blocking `recv` can be served by
another guest and `EAGAIN` becomes a limitation rather than a design. Nothing in this branch suggests
it will; `fork` runs a child to its exit in one thread, and changing that is a milestone of its own.

If `std` grew a stable `UnixStream::peek`, the `AF_UNIX` readiness rule could be measured the same way
as `AF_INET`'s. It has not: `peek` on a Unix stream is behind `unix_socket_peek` as of this toolchain,
which is why an `AF_UNIX` pair is engine-owned here and its readiness is the buffer's own length.
