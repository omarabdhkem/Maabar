# State, 1 January 2027, 10:20 EET

Where the repository is, what runs, and what stops. **Everything below this section is dated
history** - the 30 December block, then the 28 December one - and several of their conclusions are
superseded. They are kept for their evidence, not their conclusions. Where this section and one of
them disagree, this section is what the tree does.

## Where the work is

`main` is `2175a29`. The branch `kernel-gate-prot-none` is merged: PR #4 landed it at `724c6e7`,
and the class-241 slices land on top of it. The engine pin is `967b8f3` (short form in
`Cargo.toml`), and every run stamps `engine=967b8f3b6e4f` on its summary line.

Measured at `f7576b4`, with the real image present:

```
cargo clippy --workspace --all-targets -- -D warnings   clean
cargo test --workspace                                 221 passed, 0 failed
cargo test --workspace --release                        221 passed, 0 failed
```

Those are the numbers as measured at `f7576b4`, by the author of this section. They are not
re-measured at `2175a29`, which is main as of this commit: the only change to what the tests run
between the two heads is `[profile.release] overflow-checks = true`, which is the next paragraph.

Both profiles, because `overflow-checks = true` is on in the release profile now: a release-only
gate cannot see an arithmetic overflow that panics in debug, and one slice reported 650 passing
tests on a release-only run while three panicked in debug.

**The gate is not self-contained in a fresh clone.** The guest fixtures are generated, not
committed, so a clone that has never run `scripts/build-guest.sh` fails
`a_discovery_in_a_forked_child_leaves_the_parent_its_own_run` on a missing `guest/bin/fork_child.elf`
and looks like a regression. Run the script first - it builds 58 fixtures and needs
`rustup target add aarch64-unknown-none` - and then the numbers above are the numbers.

## What runs, and what stops

The image is busybox for AArch64, sha256
`61781806ad3650b0b9d2b3fc6971e2bffdca967af1a95375abd0578bafff14fb`.

Runs to its own exit, at `f7576b4`:

```
busybox sh -c 'echo hi'
summary exit=0 engine=967b8f3b6e4f fault_address=none steps=23570 translations=98 entries=37 syscalls=32 out_bytes=3 err_bytes=0
```

and prints `hi`. `echo hi` exits 0, `true` 0, `false` 1, `pwd` 0 with `/`, `uname` 0.

Stops in the engine:

```
busybox ls --root /
summary exit=none engine=967b8f3b6e4f fault=Refused word=0x3c820460 guest=0x400b30 symbol=0x400a40 steps=7241 translations=20 entries=21 syscalls=20 out_bytes=0 err_bytes=0
```

Twenty supervisor calls are answered before the refusal, including the directory descriptor, and
the process exits 1. The word is a 128-bit vector load or store row.

## `busybox ls /` does not terminate, and the cause is not yet known

Written down as a result, not as a gap, because it is a fact about the emulator rather than about
the slice that found it. At the head that added `AT_EMPTY_PATH`, with the pinned busybox image and a
root directory holding one file:

```
maabar /tmp/busybox-arm64 --root DIR --guest-output --arg-string busybox --arg-string ls --arg-string /
maabar /tmp/busybox-arm64 --root DIR --stats  --arg-string busybox --arg-string ls --arg-string /
maabar /tmp/busybox-arm64 --root DIR --trace 40 --arg-string busybox --arg-string ls --arg-string /
```

- The first printed nothing and was killed at **100 s**. The second printed nothing in **25 s**. The
  third printed nothing in **60 s**.
- `--guest-output` was set, so any byte the guest wrote would have appeared: this is silence, not
  output that went somewhere else.
- No stop, no refusal, no summary line in any of the three.

**The cause is undetermined**, and the three candidates are different bugs in different places: a
loop in translated code, a block in a host call that never returns, or a spin before the guest is
reached at all. The instrument that would separate them reports at the end of a run, so a run that
never ends reports nothing - which is why the first thing built for this is a step ceiling
(`--max-steps`), and why the ceiling alone does not settle it: a run stopped by the ceiling returns
to the emulator's loop between block entries, so a hang *inside* one entry or before the first one
looks the same as a hang in the guest's own loop. The next instrument has to see inside an entry.

## The census

`maabar-census` over the same image at this head: **216 of 224 refused words, in 40 classes covering
48 in all**. The count is over function bodies, so it is smaller than a sweep of every executable
section, and it moves when the walk's own splitting rules move: bounding each body to the section
containing its start took it from 647 words in 118 classes to this, because 552 bodies had been
starting in `.rodata` where a pointer seed pointed.

`BUSYBOX_BODIES` in `crates/maabar-tests/tests/bodies_without_symbols.rs` is **39,507**. It moves
when the engine's decode set changes, when the walk's splitting rules change, and not when the image
changes - the test is pinned to one image by sha256.

## A socket reaches whatever the host can reach

This is the first thing in the emulator that leaves the directory the run was given, and it is worth
reading before a guest is run rather than after.

A guest that connects to an address connects from the host: the host's routes, the host's resolver,
the host's privileges. A guest that connects to a machine on the same local network reaches that
machine, not a copy of it and not a stub, and a guest that connects to a public address is
indistinguishable from the host doing it. There is no filtering here and none is implied. A run that
should not have the network is a run whose guest does not open a socket; the switch that refuses
`socket` by name is step 4 of `docs/MILESTONE-16.md`, not something the engine does today.

What the engine does own is the descriptor: a host socket lives in the same table as every other
object, the table lives in the process, and the process is dropped when the run returns its report,
which closes the host descriptor. A guest that exits with a socket open leaves nothing behind on
either side - proved by `a_socket_open_when_the_process_ends_leaves_no_host_descriptor_behind`, which
counts the host's own descriptors around a run that binds a listener and never closes it.

### `connect` does not wait, and `SO_ERROR` says how it ended

The one call in this engine whose duration used to depend on the network no longer has one. `connect`
opens the stream non-blocking and answers the guest the way a kernel does: `0` when the handshake
finished at once, `-EINPROGRESS` when it is still going. The guest polls for writability and asks
`getsockopt(SO_ERROR)`, which answers `0` for a connection that completed and the pending error for one
that failed, clearing it as it reports. `read` and `write` on a socket that is not connected answer
`EAGAIN` rather than reaching a stream with no peer. `CONNECT_TIMEOUT` and its 200-millisecond guess
are deleted, not kept as a fallback.

The cost is the first hand-written FFI in the core: `socket`, `connect`, `poll` and `getsockopt` in
`crates/maabar-core/src/host.rs`. The consequence is the one worth knowing before running a guest that
does not retry: the moment the descriptor is non-blocking, every operation on that socket can answer
`EAGAIN`, and a program that does not retry its read will see an empty result rather than a wait. The
`tcp_echo` fixture is that program, and it is what caught the change - it now does the poll-and-
`SO_ERROR` protocol itself.

Measured at milestone 16: core lib 83 passed, census 190, clippy clean, and the files suite 14 tests
in two filtered halves (`-- guest` 9, `-- --skip guest` 5) that partition it. The head those numbers
were taken on is not in this repository any more, so they cannot be re-checked here: they are a
figure for that milestone, not a claim about this tree, whose census lists 239 tests.

## One process runs at a time, and that is the next milestone

`fork` runs the child to its exit inside the call, and only then does the parent continue. That is
enough for fork-work-wait, which is the shape of almost every program that forks, and it is not enough
for a program whose child has to make progress alongside it. `docs/MILESTONE-14.md` says it in its own
words: "a program that expects its child to make progress alongside it will behave differently here,
and that difference is the one thing in this milestone that a working program can trip over". A limit
the tree itself calls a known wrong behaviour for a working program is a defect to fix, not a scope to
document.

The counter-example is in the tree: `guest/pipe_fork_flow.rs`, a parent and a child moving 128 KiB
through one pipe that holds 64 KiB, so neither can finish alone. It is the shape of `cat big | wc -c`,
and its test is `a_parent_and_child_move_more_than_a_pipe_holds`, ignored with the reason naming
milestone 17. It fails today with a bound rather than hanging - both loops give up after a set number
of `EAGAIN` answers and the parent reports the bytes it read, the turns it took and the child's status
word - so today's failure is a printed "the child never ran" and not a dead test binary.
`docs/MILESTONE-17.md` is the plan that turns it green.

## The engine runs a real program

Not a fixture written to fit: `/workspace/probe/hello_aarch64` is a statically linked Rust binary with
`std` behind it, 5,130,736 bytes, sha256 `6e0d1975b8304e80e39b5e2c...`, built from an 89-byte
`hello.rs` that sums 1..=10, prints and exits 3. Run through the engine at the pin of that day,
which is no longer in the engine's history:

```
hello 55
bodies=4263 translations=212 entries=15 syscalls=15 steps=3552
```

It printed, and it exited with the status the source asked for. 212 translations over a code map of
4,263 bodies is a real program's whole startup and shutdown, which is the strongest evidence in this
document that the engine runs something nobody wrote to fit it. The binary lives outside this
repository, so the path and the hash are the identity; a copy built reproducibly inside the tree would
be better than either.

## The loader needs a symbol table, and that is the next breadth item

A real AArch64 program was fetched and pinned to find out where the engine stops on something nobody
here wrote: Debian's `busybox-static` for arm64, suite `bookworm`, version `1:1.35.0-4+deb12u1+b1`,
`.deb` sha256 `732c9135...` checked against the archive's own `Packages` entry and nothing else.
`scripts/fetch-real-image.sh` reproduces it byte for byte from `scripts/real-images.lock`.

**It does not run, and it does not get as far as a syscall.** The loader refuses it:

```
maabar: the guest image has no function bodies in an executable segment
```

The cause is the shape of the loader rather than a missing call: function bodies come from the image's
static symbol table, and a distribution binary is stripped - this one has no `.symtab` and no
`.dynsym`, only the executable sections `.init`, `.plt`, `.text`, `__libc_freeres_fn` and `.fini`.
`maabar-census` agrees from the other side: `0 bodies, 0 words, 0 refused`.

So the gap between "runs our fixtures" and "runs a real program" is not `SOCK_DGRAM`, `select` or
`sendmsg`. Every one of those is a call a program makes after it starts. This is the loader: until a
body can be found without a symbol table - from the entry point and the PLT, or by sweeping the
executable segments - no binary from a distribution loads at all, and `sh`, `coreutils` and `busybox`
are all in that set. That is what breadth means here, and it is now measured rather than guessed.

## Milestone 18, and the two halves that were already built

The wall that stopped a real binary was measured, not guessed: Debian's `busybox-static` for arm64
does not load, because function bodies came from the static symbol table and a distribution binary is
stripped. Milestone 18 was first written claiming three causes. Two of them were already in the tree,
and saying so is part of the record:

- **Bodies without symbols: the one that is missing.** It is the engine's, not this side's: the
  engine's `LoadedLibrary` refuses an executable at the pin this branch builds against, so its code
  map cannot be asked for the bodies. The change is on the engine's side, and the gate here is one
  command - `maabar-census /tmp/busybox-arm64` reading the engine's own body count instead of `0`.
- **Fixed addresses: already built, now proved.** `guest/fixed_addresses.rs` is linked at `0x400000`
  and the suite asserts the mapped bases equal the image's own `vaddr`s, and that a guest reads a
  marker byte out of its own segment.
- **TLS: already built, now proved the way glibc uses it.** `guest/tls_from_tpidr.rs` declares
  busybox's own shape - 40 bytes of `.tdata` in a 152-byte block - reads `TPIDR_EL0` rather than being
  handed the block, and checks the image's word and a zero-filled `.tbss` byte.

The lesson is the plan's own defect and it is worth more than the plan: a document written from a
binary's headers without reading the loader claimed two things were missing that had tests. Read the
code before writing the plan, the same way a number is read at the head it was measured on.

## Getting this branch from a bundle

The branch is also carried as a git bundle, `maabar-kernel-gate-prot-none.bundle`, because a branch
that exists in one filesystem is one disk away from not existing. Restoring it needs the branch named
on the command line:

```sh
git clone -b kernel-gate-prot-none maabar-kernel-gate-prot-none.bundle maabar
```

or, into a repository that already exists:

```sh
git fetch /path/to/maabar-kernel-gate-prot-none.bundle kernel-gate-prot-none:kernel-gate-prot-none
```

**`git clone <bundle> maabar` is not enough and it fails quietly.** A bundle records no `HEAD`, so
that clone prints `warning: remote HEAD refers to nonexistent ref, unable to checkout`, leaves you on
an empty `master`, and looks like a successful clone of nothing. Both commands above were run against
the bundle that carries this file: the first checks out branch `kernel-gate-prot-none` with its full
history and a working tree, the second leaves an empty tree with no `HEAD` to resolve.

There is no hash and no commit count in this section on purpose. A note that travels inside the
artifact it describes is one commit stale the moment anyone touches the artifact, and the numbers
would be wrong exactly when somebody needs them. What is written here is the invariant: with the
branch named, the clone gives you the branch and its history; without it, you get nothing and a
warning you have to read.

## The gate, as it stands

All three lines are automated and they answer different questions:

1. our run against our record - consistency, `the_real_image_still_does_what_its_record_says`;
2. our run against the kernel's recorded answer - correctness as far as a file can carry it,
   `the_real_image_matches_what_a_kernel_does`;
3. the record against a kernel that is running - `the_record_is_what_a_kernel_still_does`.

Each was shown to fail before it was believed. Line 3, against a stand-in kernel that writes
`hello 27`: red, while lines 1 and 2 stayed green - which is the state this tree was in for hours.
Against a kernel reporting 7.1.0: red, naming both versions. With the image present and no kernel
found: red, rather than a skip, because a check that quietly stops happening is the failure this
line exists to catch.

## The image, and the recipe that reproduces it

`docs/IMAGE.md` carried a recipe that builds a different image (5,130,672 bytes, `hello from
aarch64`). It now carries the one that reproduces the recorded image: 5,130,736 bytes, SHA-256
`6e0d1975b8304e80e39b5e2c3991090225f1bb290ec27b4b540138e0bf0f400d`, `hello 55`, exit 3 from
`qemu-aarch64` 7.2.0. A number belongs to the head it was measured on, and for this image that
includes the bytes of the image itself.

## `PROT_NONE`, and what is still not enforced

A guest that maps a page no-access and stores into it now faults at the store's address. At
`880d926` the same fixture ran to its own exit, status 7, with the store landing: the silent
corruption the guard-page case is made of. `mmap` with `PROT_NONE` reserves without mapping,
`mprotect` moves a range either way, and `munmap` frees a reserved page.

Not enforced: read against write against execute. The engine's guest memory is one byte region per
mapping with no page protection, so a page that may be read but not written is a page the engine
will write. That needs a permission check on every access, which is the engine's to add.

## Milestone 11: the file model

`--root DIR` gives the guest a directory. A path under it opens the real host file; `read`, `write`,
`writev`, `lseek`, `fstat` and `close` act on it; `..` resolves and stops at the root, a symlink out
of it is refused, and so is every path when no root was given. A directory opens with `O_DIRECTORY` and is read with
`getdents64`; `mkdirat`, `unlinkat`, `renameat` and `chdir` make, remove, move and walk them, and
`newfstatat` reports a real path. `guest/file_read.rs` reads a
file and writes its bytes to standard output (30 steps, 4 calls, exit 0), and `guest/dir_walk.rs`
lists a directory (163 steps, 10 calls, exit 0). `docs/MILESTONE-11.md` has the refusals, the tests
and what it does not claim: no sockets, no permissions, no `symlinkat`/`linkat`, and a root that is
not a jail. The listing is live; the snapshot it used to be was a divergence with a test, and that
test was deleted on purpose when the listing became live.

The real image's record is unchanged by all of it: 3552 steps, `hello 55`, exit 3.

## Milestone 12: pipes, and what a descriptor names

`pipe2` makes a pipe and writes its two ends into the guest's array; `read`, `write`, `writev`,
`close`, `fstat`, `fcntl` and `ppoll` answer for both. The design decision is written down before
the code in `docs/MILESTONE-12.md`: a descriptor is a tag and the object lives in a table the process
owns, so one pipe is one buffer with two tags on it and the end is part of the tag. A read that would
wait answers `EAGAIN` - one thread, nobody to wake it - and a write to a pipe nobody can read answers
`EPIPE` rather than raising a signal this emulator does not deliver. Blocking is a divergence with a
test that asserts it, the same shape as the snapshot listing's: `EAGAIN` is what a read that a kernel
would wait in returns here.

Calls this emulator refuses on purpose now name themselves in the stop: `fchmodat is not answered by
this emulator` rather than `unanswered syscall 53`.

## Milestone 13: execve, as far as step 3

A guest may run another program. `execve` reads the path and the guest's own `argv` and `envp` out of
its memory, resolves the path with the same `resolve` the file model uses, checks the first twenty
bytes for an AArch64 ELF header, and comes back as `Answer::Exec` with the request. The run loop makes
the exchange: the process is kept - descriptors, root, working directory, what it has written - and
the image is replaced.

The refusals are a chroot's, and they return to the guest rather than stopping the run: `EACCES` for a
path that leaves the root, `ENOENT` for a path that is not there, `ENOEXEC` for a file that is not an
AArch64 ELF, `EFAULT` for a pointer the guest does not have. A guest with no root at all is refused by
name, the way `openat` refuses one, because a guest with no files cannot exec.

What a run shows: `guest/exec_second.rs` execs `/second` under its root and exits with the errno when
it is refused. With `exit_status` as `/second` the run ends 42, which is the second image's status and
not the first's; with `file_read` as `/second` it prints the file it read, so the root outlived the
image; with nothing there, a text file, or an x86-64 header it ends 2, 8 or 8; with a symlink out of
the root it ends 13. The calls of both images are in the log in the order they happened, and the steps
add up. Each of those was made to fail on purpose: dropping the exec request fails the two runs that
need it, and clearing the root on the exchange fails the one that reads a file afterwards.

Step 4 is in too: the new image's entry block is the guest's own `argv` and `envp`, laid out the way a
kernel lays them out - `argc`, the pointers, both terminators, the auxiliary vector, then the strings -
and `AT_EXECFN` names the path the guest asked for. `guest/argv_echo.rs` prints `argv[1]` and exits
with `argc`, so a run that execs it reads back both the word the guest passed and how many there were;
`guest/exec_after_chdir.rs` chdirs to `/sub` and execs `guest/read_relative.rs`, which opens `rel.txt`
by a relative path, so the directory the process carries is checked rather than assumed. Red runs:
ignoring the vectors fails the `argv` test and leaves the directory test green; resetting the
directory on the exchange fails the directory test and leaves the `argv` one green.

The exec path shares `argv[0]`'s string when the two are the same bytes, which is what a kernel does
with those two pointers and which is why the golden record did not move: the block of an image the
emulator starts is byte for byte what it was, and the first draft, which gave the path a string of its
own, moved the guest's stack block by eight bytes and turned the record red. The record is the oracle
and it does not get rewritten to accommodate a change that had no business touching it. A test pins
both cases - one string when the bytes are equal, two when they are not - and fails when the sharing
is removed.

Step 5 is in: `O_CLOEXEC` is a state now. `openat`, `pipe2` and `dup3` mark a descriptor opened with it,
`fcntl(F_GETFD)` reports it and `F_SETFD` sets or clears it, and a successful exec closes every marked
descriptor before the new image starts; a refused exec closes nothing. The test is the one that had to
be written first: open with `O_CLOEXEC`, exec, and the second image's `read` on that descriptor has to
fail - with a control one flag apart, where the same open without the flag leaves the descriptor
readable. Removing the close fails the first and leaves the control green, which is what says the test
is about the flag and not about a descriptor table that was never reached.

## Milestone 14: fork, as far as step 3

A guest may fork. `clone` (220) makes the child: a copy of the address space, a copy of the process's
descriptor table with the objects behind it shared, the same root and working directory, and the same
instruction to continue at with zero in `X0`. The parent is answered with the pid it was given. There
is one thread, so the child runs at the fork point, to its exit, through the same loop the first image
runs through; the parent then continues. The run reports what its children exited with, and the
child's calls are in the run's log in the order they happened.

What the fixture shows in one run: `guest/fork_child.rs` makes a pipe, forks, has the child write
`child` into the pipe and set a word in its own data segment, and has the parent read the pipe, print
what it read, and check that its own copy of that word is still zero. The run prints `child`, exits 9,
and reports one child at pid 2 that exited 7 - so the child ran, the descriptors were shared, and the
memory was not. Copying the child's objects instead of sharing them leaves the parent reading nothing;
that is the red run this test was proved against.

Step 4 is in: `wait4` takes the status away. The child's exit code is written into the guest's own
word the way a kernel encodes a normal exit (`status << 8`), the child is reaped, and a second wait for
the same pid answers `ECHILD` - which is what a program that waits twice has to be able to rely on, and
what separates a zombie from a child that never died. `-1` waits for any child and a pid waits for that
one; a process group or an option this emulator does not implement is `EINVAL` rather than a guess. The
parent never blocks, because its child has already run to its exit.

`guest/fork_wait.rs` is the proof: it forks, waits, decodes the status to 7, waits again and requires
`ECHILD`, then reads the pipe the child wrote. The run exits 9 when all four hold. Making `reap` a no-op
fails it on the second wait, which is the assertion that earns the step. Two more fixtures cover the
other side: a wait with no children, and a wait for a pid that is not a child, both `ECHILD` and both
carried on rather than stopping the run.

Step 5 is the edges, written down rather than built: `kill` and `tgkill` stay refused by name, signals
stay accepted and ignored, a child that faults stops the run instead of reporting a signal status, and a
grandchild is not in the run's report.

## Milestone 15: directories, as far as step 4

A directory stream has a position a guest can use. `OpenDir` keeps a byte offset into the sorted
listing rather than the last name it handed out, `getdents64` starts at the first record at or after it
and reports the next record's offset as `d_off`, and `lseek` on a directory answers and sets that
position instead of `ESPIPE` - so `rewinddir` works, and a guest that saved a `d_off` comes back to the
record after it. `SEEK_END` on a directory is `EINVAL`: the end of a listing is a byte count a guest can
find by reading it, and inventing one would be a guess.

The price of a live listing is written into the type: the position is a position in the listing *as it
is now*, not a cookie from the past, so a directory that changed under the guest can move the entry a
saved position lands on. `docs/MILESTONE-15.md` says so at the top, next to the other limit - nothing in
the file model follows a symlink.

What the test shows: read a record, take its `d_off`, read the next, rewind with `lseek(fd, 0, SEEK_SET)`
and get the first record again, then seek to the saved offset and get the one that followed it.
Reverting the directory seek to `ESPIPE` fails it, which is what says the test is about the position.

A listing opens with `.` and `..` before the names, and every record carries its own `d_type`:
directory, regular file, fifo, character device, block device, link, socket. `..` at the root carries
the root's own inode, so a guest that walks up cannot name the host's parent; the test that catches a
resolver walking past it is `a_chdir_up_from_a_subdirectory_lands_in_the_root_and_getcwd_agrees`, which
chdirs into a subdirectory, chdirs `..`, and requires `getcwd` to answer the root - not an error, and
not the host's own parent.

`chdir` is tested where it bites: up and down with a relative open after each, a file (`ENOTDIR`), a
path out of the root (`EACCES`), and `getcwd` after each. A directory removed while a descriptor is
open on it reads as an empty listing rather than as a broken descriptor, which is what the host's own
answer to that amounts to: the descriptor is still open and its listing has run out.

Still a limit and not a design: nothing in the file model follows a symlink. `docs/MILESTONE-15.md`
says so at the top, next to what widening it would take.

## Still open

- The reference interpreter cannot compile the image (`0x9e660008`, an FP move, at code offset 12),
  so the backend differential stays closed and `qemu-aarch64` is the oracle.
- `mapping_top` only moves down, so an address freed by `munmap` is not reused.
- The `map-interior-entries` work and this branch are unmerged; the pin is still the engine commit
  `main` names, and moving it is the owner's call.

# State, 28 December 2026, 13:48 EET

Where this repository is, what is waiting, and what the next person should do first. Written during
an overnight run on `milestone-10-syscall-table`; every number here was measured on the head named
beside it, and where a number belongs to another head, that head is named with it. The section directly
below stands on its own: it says where the real image stands, what closed tonight, and what is open.

## Where the real image stands

The image does not print yet. This branch, engine pinned at `ff2bfc9`, 96 tests, fmt and clippy clean by
exit status. The run is deterministic: two consecutive runs give the same line.

```
summary exit=none fault=GuestFault fault_address=0x7fff00001006 steps=3824 translations=19 entries=5 syscalls=4 out_bytes=0 err_bytes=0
```

Four supervisor calls are answered - `set_tid_address`, `ppoll`, `openat` of `/dev/null` returning
descriptor 3, and one more on the same path - nineteen bodies are translated, and the run stops on a data
access six bytes past the end of the page mapped above the initial stack pointer. The stack pointer is
healthy throughout (`0x7ffefffffe50` at the stop).

### The walls closed tonight, in order

1. **The stack pointer went to zero across the atomic helper.** `0xc85f7c40` at `0x26d0d0` is `ldxr x0,
   [x2]`; the engine's compare-and-swap mask did not look at bits 23:21 and decoded it as a
   compare-and-swap with `Rs = 31`, and the lowering wrote that field through `register_offset(31)`, which
   is the frame's stack-pointer slot. Engine-side; fixed at `626edcc`, with the tests in
   `crates/maabar-tests/tests/stack_pointer.rs` red before and green after.
2. **The atomic path itself.** `ldxr`/`stxr` and the mask, then the multiply-add family (`0x9b257cc5` is
   `smull x5, w6, w5`, not `madd`), landed in the engine across `9cd400d` and `206f5f1`.
3. **`openat` answered `ENOENT` for every path.** A fabricated answer of the same class as a plausible
   zero. It now serves `/dev/null` on `AT_FDCWD` into a real descriptor and refuses every other path by
   number, naming the path in the refusal.
4. **The page above the initial stack pointer was unmapped.** The arguments region was mapped only as far
   as the block itself (256 bytes). It is a whole zero-filled page now.
5. **`AT_RANDOM` and `getrandom` read the host's randomness.** Two runs of the same image differed by five
   steps and one supervisor call. Both now use fixed seeds and the run repeats exactly.
6. **Two readings of the guest that were wrong.** The argument block does not carry the end of the mapped
   region, and the auxiliary-vector walk is not skipped - its stores land in `libc.auxv`
   (`AT_PHDR` = `0x200040`, `AT_PHENT` = `0x38`). Both are recorded below with their evidence.

### Withdrawn: the x20 reproduction was a fixture error

An engine-side report that a pair store and restore lost `x20` was a fault in its own fixtures, not in the
engine, and it is recorded here so nobody picks it up as evidence. Three separate errors: a branch
displacement that aimed sixteen instructions past its target, a test that had lost its `#[test]` attribute
so `--ignored` collected one test rather than two, and a third case that stored to the very offset it then
restored from. With those fixed the engine's pair store and restore are clean at `27c083d`, and the
stack-pointer ring shows a carried body entering on the caller's frame. There is no stale-stack-pointer
class either.

The lesson is the one this document keeps repeating: a fixture that cannot fail proves nothing, and a
reproduction that has not been shown to fail on the unfixed head is a hypothesis, not evidence.

### What the register actually points at

`X19 = 0x7ffeffffffb8` is inside `__init_libc`'s frame, at offset `0x178` from its base `0x7ffefffffe40`,
and the slot it names holds `0x224b08` - a code address, the saved link register of a frame record whose
saved frame pointer sits in the slot below it at `0x7ffeffffffb0` (`0x7ffeffffffd0`). So the register holds
the address of the saved-link-register half of a frame record, which is a structure a backtrace walker
would legitimately point at, not a corrupted copy of anything.

### The open question is answered, and the bug is in this repository

The register watch on `x19` settles it: the guest wrote `0x7ffeffffffb8` itself, at `0x240bf8`, which is
`mov x19, x0` in `lang_start_internal`. And `x0` is right: `main` at `0x224b58` does `adr x8, -104`
(the main function), `add x0, sp, #8` and `str x8, [sp, #8]` before `bl 0x240bc8`, so `x0` is the address of
the slot holding the main function pointer. `lang_start_internal` saves its first argument in `x19`, exactly
as the ABI says. Nothing is corrupted and no register is written one slot low.

The fault is the **resume address after a supervisor call**. The ppoll this run makes goes through the
trampoline: `poll` at `0x2616d0` puts 73 in `x0` and calls `0x265254`, which branches to `0x265230`, which
rotates the arguments and executes `svc #0` at `0x26524c`. The instruction after it is `0x265250`. The
harness resumed at `0x25e330` instead - the instruction after a different `svc #0`, at `0x25e32c`, inside the
descriptor sanitiser. Everything after that point is code running in a context it never should have had: the
sanitiser's loop at `0x25e358` uses `x19` as an index, and it was entered with `x19` still holding
`lang_start_internal`'s saved argument. The walk from `0x7ffeffffffb8` to the end of the page, the two
`openat` calls for `/dev/null`, and the fault at `stack_top + 0x1006` are all consequences.

`locate` in `crates/maabar-core/src/exec.rs` is the cause: it replays from the entry state and stops at the
first `svc` with the same immediate, and this image has many `svc #0` sites. It found one and returned it.
The fix is to resume at the address the engine executed, and where the engine cannot supply it, to refuse
the call rather than guess a resume point - a guessed resume runs plausible code, which is the most
expensive kind of wrong.

### The resume fix, and the wall behind it

The engine now reports `GuestContext::exception_pc`, the guest address of the exception instruction, set
beside `fault` and `exception`; zero means no fault is set, and it is read only with the fault code. The
harness resumes at `exception_pc + 4`, and `locate` and its replay are deleted - the guess that caused every
symptom this document chased is gone rather than patched.

The run changed the moment it landed. The ppoll now resumes at `0x265250`, the instruction after the
trampoline's `svc #0`, then returns to `0x261738` inside `poll`, and the run goes on:

```
summary exit=none fault=GuestFault fault_address=0x240fd0 steps=697 translations=20 entries=3 syscalls=2 out_bytes=0 err_bytes=0
```

Two supervisor calls (`set_tid_address`, `ppoll`), 697 steps, and a fault at `0x240fd0`. That address is the
target of `b.ne 0x240fd0` at `0x240c9c`, inside `lang_start_internal`, and the instruction there is
`add x8, sp, #48`. The chain left translated code because no body starts at `0x240fd0`: a branch inside a
body targets an address the code map does not carry as an entry.

So the next wall is the map's, not the engine's: every branch target inside a function has to be a valid
entry, because the dispatcher will only enter an address a body starts at. The sanitizer loop never runs now
- `X19` stays `0x7ffeffffffb8`, the argument `main` passed, and the two `openat` calls for `/dev/null` are
gone with it.

### Reproducing the run

```sh
cargo test --workspace                                   # 96 tests
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p maabar-cli -- /path/to/hello_aarch64 --stats --trace 512 --peek 0x28fa88
```

`--stats` prints the register file and the summary line; `--trace 512` prints every body entry with its
stack pointer and every stack-pointer write with the `pc` that made it; `--peek ADDRESS` reads eight bytes
of guest memory after the run, which is how the argument block and `libc.auxv` were read. The guest's own
bytes go to the host's stdout and stderr, so `maabar image > out.bin` captures exactly what the guest
wrote; the emulator's report never goes there.

### What the run has cost, and what it has not

The engine has taken seven fixes tonight from this image alone, each found by a measurement rather than a
theory. The image still stops before the print path, and the honest statement is that the next wall is not
known: it is behind the register question above.

## main

`43ce437`. Milestones 1 to 9 are merged, linearly: the seam and the unit, the address space and
fault localisation, the thread-local block and thread pointer, the syscall boundary, the engine's
runtime, a call that returns, the guest-fault localisation, the entry stack block, and the replay's
stack pointer.

`cargo test --workspace` is 52 tests, `cargo fmt --all --check` is clean, and
`cargo clippy --workspace --all-targets -- -D warnings` is clean. The three commands are in the
README.

## Branches

- `milestone-10-syscall-table` (pushed, unmerged): the branch this document describes, at `732e101`,
  pinning the engine at `a73cc8a`. 89 tests, fmt and clippy clean by exit status. It is the one that
  carries the syscall table below, the descriptor table, the fixtures for a branch into another body,
  and the measurement script.
- `engine-main-faee369` (pushed, unmerged): the pin at the engine's own main, the census binary, the
  probe script, and the refusal fixture moved off `ADR` because `ADR` decodes now. 52 tests, fmt and
  clippy clean. It is not merged because the image still does not print, and the pin is the one
  thing that should only move when the run gets somewhere.
- `milestone-7-fault-address` (pushed, unmerged): narrows a fault replay to the bodies the runtime
  entered and grows it by the branch targets the reference interpreter needs. Two tests fail
  without it. It is unmerged because the engine now reports the fault address itself, which is the
  better source, and the decision on whether to keep the replay at all is open.
- `renovate/configure` is the repository's own automation.
- `map-interior-entries` (pushed, unmerged): splits the code map at every direct branch target and
  pins the engine at `07378aa01098db53d94d21a75bfaadf5107cb1eb`. 103 tests, fmt and clippy clean by
  exit status. It is not merged because the real image still does not print; see the measurement
  below it.

### Where `map-interior-entries` stops, measured at `07378aa`

107 translations, 13 entries, 12 syscalls with two `mmap` answers behind them, `out_bytes=0`. The
guest is inside musl's allocator and has not reached `main`. It enters `0x25fcf8`, which is
`alloc_slot+0x458`, and that body's own 76 bytes do not decode: `0x9ad80841` at offset 24, which is
`udiv x1, x2, x24`.

Which unit carries what was measured, not inferred. With the engine printing one line per unit it
builds, the unit for entry `0x261550` carries seven bodies - `0x25e7f0`, `0x25eb40`, `0x25eb58`,
`0x25eb64`, `0x25eb68`, `0x261550`, `0x26156c` - and the failing body `0x25fcf8` is not one of
them. `0x25fcf8` is entered by the guest as its own entry and translated as its own unit of one
body, so neither a carried range without a label nor a fallback carrying the wrong range produces
this refusal: the run prints no `carried range covering it` and no `unit attempt refused first`.
The sixteen-body bound is real, and a dozen units at this head carry exactly 16, but a branch into
a body that was not carried dispatches, so the bound costs dispatches rather than correctness here.

Later pins on this branch, with what each number is evidence for. At `8b7db1e` the run moves twelve
bytes and stops on `0xb374cf43` at the same body's offset 36 - the bitfield insert form, which the
engine decodes and refuses on purpose. At the next pin - one that is no longer in the engine's
history - that word lowers, the guest leaves `alloc_slot` for `__libc_malloc_impl`, and the run
reaches 113 translations, 13 entries and 12 syscalls with `out_bytes=0`, then refuses `0x6b140074`
(`subs w20, w3, w20`) at `__libc_malloc_impl+0x390`, a 32-bit ADDS/SUBS the decoder has no arm
for. That pin has a known-wrong path: its BFI half is wrong, and the run's word is BFI - immr 52,
imms 51, so lsb 12 and width 40 - which is the wrong half, so 113 at that pin is evidence that the
guest moved and nothing crashed, not evidence that its values were right. At `e4ce4bb`, the engine's amended insert, merged as main `db86a52`, the run
reproduces that position byte for byte: 113 translations, 13 entries, 12 syscalls, `out_bytes=0`,
the same refusal at `__libc_malloc_impl+0x390`. That position is therefore the baseline - it was
reached through an insert that is right for the word it passed through (BFI, immr 52, imms 51).

At `1e2b259` the 32-bit `ADDS`/`SUBS` arm carries the run out of `__libc_malloc_impl` and into
`__aarch64_swp4_rel`, a libc atomic helper: the guest is taking a lock. It stops there on
`0xb8608020` (`swpl w0, w0, [x1]`), which the decoder does not have - the atomic group carries
`CAS` and nothing else. The count at that pin is 112 translations, 13 entries and 12 syscalls, one
translation *fewer* than the baseline. That is the first time tonight a count went down while the
guest moved forward: the path diverged before units that no longer get built. So the counts are not
a progress measure - the guest's position is, and a count is only comparable between two runs that
walk the same path.

The debug line that names the entry now reads `refusal during the chain entered at 0x261550`. It
said `refusal while translating entry 0x261550` before, which read as though that entry were the
failing unit and sent both this side and the engine owner looking for a carried range in a unit
that never held the word.

## The syscall table, as of this branch

`write`, `writev`, `exit`, `exit_group`, `brk`, `mmap` (anonymous only), `getrandom`,
`set_tid_address`, `ioctl`, `prctl`, `mprotect`, `sigaltstack`, `rt_sigaction`, and the descriptor
and identity calls: `close`, `read`, `dup`, `dup3`, `fcntl`, `fstat`, `newfstatat`, `lseek`, `getcwd`,
`uname`, `getrlimit`, `prlimit64`, `gettimeofday`, `clock_gettime`, `rt_sigprocmask`,
`set_robust_list`, `ppoll`, `openat`, `readlinkat` and `sysinfo`. The heap grows up from the first page after the image; an anonymous mapping grows
down from the page below the thread block. Everything else refuses by number, including `futex`,
`tgkill`, `munmap` and `mremap`: a futex that returns success in a process with one thread is a lie
that hides a real concurrency bug, and there is no unmap to promise.

**What each of those answers is grounded in.** `read` is end of file on input because the emulator
gives the guest no input. `lseek` is `ESPIPE` because a stream has no position. `fstat` reports a
character device with the bytes written to that stream as its size, and `-1` for the user and group
because this process has no identity and zero would be a claim to be root. `newfstatat` is `ENOENT`
because there is no filesystem. `getcwd` says `/`. `uname` names `Linux` and `aarch64` because that is
the ABI and the instruction set, and carries this emulator's own version rather than a kernel's.
`getrlimit` and `prlimit64` report the stack the loader actually maps, not the host's limit: a guest
told it has 8 MB and faulting at 64 KB would size a thread's stack wrong. `clock_gettime` and
`gettimeofday` are the host's clock, and `rt_sigprocmask` keeps the mask and delivers nothing.
`openat` and `readlinkat` are `ENOENT` for every path, because no path names anything here and handing
back a descriptor on an invented `/dev/null` would tell the guest it had opened a file it never had.
`sysinfo` reports the host's own numbers - memory, uptime, load averages scaled by 65536, the
process count - because on a real kernel the kernel is the host; `mem_unit` is 1, so every number is
in bytes, and the high-memory fields are zero because this architecture has none. `ppoll` reports the
readiness this process really has - standard output and standard error writable,
standard input never readable, a descriptor that is not open `POLLNVAL` - and refuses only the case
with no answer: nothing ready and an infinite timeout, which cannot be waited out by a process whose
streams cannot become ready.

**The musl startup path, read off the image.** `__init_libc` calls `ppoll` and `openat`, `__init_tp`
calls `set_tid_address`, `static_init_tls` calls `mmap`, `abort` calls `rt_sigaction`, `tgkill` and
`rt_sigprocmask`, `_Exit` calls `exit_group` and `exit`, and `__stdio_write` - the only thing on the
path that emits the buffered bytes - calls `writev`. No `futex`, `fstat` or `fcntl` is on that path;
those belong to the Rust runtime's own init. So every call on musl's way from entry to the flush is
answered here, and `writev` is the call the printing actually goes through.

**A guest's entry stack carries a real auxiliary vector.** `argc`, `argv[0]`, the two terminators,
then `AT_PHDR`, `AT_PHENT`, `AT_PHNUM`, `AT_PAGESZ`, `AT_BASE`, `AT_FLAGS`, `AT_ENTRY`, `AT_HWCAP`,
`AT_SECURE`, `AT_RANDOM`, `AT_EXECFN` and `AT_NULL`, with the name and the 16 random bytes above
them. `AT_PAGESZ` is the same constant the loader guards the stack with and rounds `brk` and `mmap`
to; `AT_PHDR` is resolved against the segment that contains the header table and is 0 when none
does; `AT_HWCAP` is 0 because the engine implements the base set and none of the optional
extensions; `AT_UID` and its group are absent rather than zero, because this process has no identity
to report. Fixture `auxv_walk` walks the vector itself and prints seven lines, and the test compares
those printed numbers with the loader's own, so the two cannot drift apart.

**A body ends where the next symbol that describes code begins.** `lld` emits a `NOTYPE` symbol for
every label in an assembly body, and ending a body at one of those cut a function in two, which made
a conditional branch over the label name an address no body held. A local label carries no extent, so
it is not a body. Bodies also end after every supervisor call and after every `BL`/`BLR`: the engine
enters only an address the code map names as a body, and both a resumed guest and a returned one come
back to the instruction after the call.

**A continuation resumes the chain; it does not call it afresh.** `TranslationRuntime::call` zeroes
`X30` to mark a chain root, which for a continuation throws away the return address the guest needs,
so the `ret` after a `write` went to zero and the run ended silently with the output written and no
exit status. The loop calls only for the process's first entry and resumes every entry after that
(Barzek `1fc66ae` adds `resume`). Fixture `resume_after_syscall` is that shape - two functions, each
writes a line and returns - and asserts both lines, three calls and exit 0.

**The output path is proven end to end.** A guest's `write` and `writev` bytes go to the host's own
stdout and stderr; the emulator's report goes to stderr, so `maabar image > out` gives exactly what
the guest wrote. `scripts/prove-output.sh` checks two fixtures byte for byte: `write_hello` prints
`hello\n`, and `writev_regions` prints `helloworld\n` from a vector whose two buffers sit in the
code region and the data region, which the loader maps separately.

**The anomaly is closed.** It was the engine's: nothing cleared the previous fault when a run
started, so a resumed body left at its first memory access because the context still carried the
fault from the call just answered. Barzek #240, `821e798`, clears `fault`, `exception`,
`fault_address` and `fault_address_valid` at entry. Pinned at that head, the 13-instruction repro
passes (two calls answered, exit 0) and the 5.1 MB image now reaches `memset`:

```text
maabar: memset refused by the engine at 0x264b30: unsupported ARM64 instruction 0x4e010c20 at code offset 0
```

with the bytes at file offset `0x54b30` being `20 0c 01 4e`, `Q`=1, size=0, `Rd`=v0, `Rn`=v1: the
three-same SIMD data-processing group, the largest family left in the census.

**Where it stops at the engine's `1fc66ae`** (which decodes the three-same group and the byte form of
the SIMD&FP load/store):

```text
maabar: memset refused by the engine at 0x264ba4: unsupported ARM64 instruction 0xad010000 at code offset 116
```

That word held from `1fc66ae` to `4761edf`. Barzek `718a18c` lowers the pair in its offset form and
the run gets 28 bytes further, to `0x264bc0` on `0x7a402820`, still inside the same `memset` body and
still inside its first entry into the engine:

```text
maabar: memset refused by the engine at 0x264bc0: unsupported ARM64 instruction 0x7a402820 at code offset 144
```

Barzek `5a87ccc` lowers the conditional compare and the run gets 52 bytes further, to `0x264bf4` on
`0xd50b7423`, still inside the same `memset` body and still inside its first entry:

```text
maabar: memset refused by the engine at 0x264bf4: unsupported ARM64 instruction 0xd50b7423 at code offset 196
```

The bytes at file offset `0x54bf4` are `23 74 0b d5`, class bits 31..21 = `11010101000`, which the
census calls branch, exception or system. That class is not big and the word is rarer still: 1078
words in the executable segments, 11 distinct, 1000 of them the one that decodes (the run steps over
one at `0x264bec`), and `0xd50b7423` appears exactly once in the image. The word four past it is a
backward branch, so this is the loop in `memset` and the body cannot finish until the word decodes.
`eed05d3` (Q LDR/STR) never moved this wall because the image's path does not need that form, and
`452b1ca` does not either: it lowers `DC ZVA` - the name comes from the engine's own decoder comment,
not from a disassembler - but its pattern is `word & 0xffff_fc1f == 0xd50b_7400`, which clears bits
9..5 and keeps bits 4..0. `Rt` is bits 4..0, so that pattern accepts only `Rt = 0`, and this image's
word is the same instruction with `Rt = 3`. The engine's differential test uses `0xd50b7420`,
`Rt = 0`, which is the one register the mask accepts, so it passes. With the mask on the right field,
`0xffff_ffe0` against `0xd50b_7420`, both words match: `0xd50b7423 & 0xffffffe0 = 0xd50b7420`.
`5dc0be3` fixes the mask - 21 fixed bits with `Rt` free - and the run moves 40 bytes to `0x264c1c`
on `0xad820060`, code offset 236, still in the same body and the same entry:

```text
maabar: memset refused by the engine at 0x264c1c: unsupported ARM64 instruction 0xad820060 at code offset 236
```

That word is the only member of its class, bits 31..21 = `10101101100`, in the whole image: one word,
one site. It is the indexed form of a pair the engine already carries in its offset form, and the
image shows both two instructions apart - `0x264c18` is `0xad010060`, the offset form, which decodes,
and `0x264c24` is the loop's backward branch. The mnemonic is not named from memory anywhere here:
there is no AArch64 disassembler in this environment.

`3df0c98` lowers the indexed form and the run leaves `memset` altogether: two more call targets are
translated (4 -> 6) and the run stops in musl's thread-local-storage init instead:

```text
maabar: an instruction at offset 248 in a body the engine did not name: unsupported ARM64 register X31 at code offset 248
```

The body is `static_init_tls`, at `0x25e5b8`, and offset 248 puts the word at `0x25e6b0`:
`0xcb0103e1`, bits 4..0 = 1, bits 9..5 = 31, bits 20..16 = 1, bit 21 = 0, bits 28..24 = `01011` - the
ADD/SUB shifted-register form, in which `Rn = 31` is the stack pointer. The engine's arm for that
form checks `rd`, `rn` and `rm` with `check_registers`, which accepts only 0..30, so it refuses the
stack pointer; `check_gpr_or_sp` sits in the same file and accepts it. Finding it took a search rather
than a report: 222 bodies are at least 252 bytes long, and exactly one of their words at +248 is
refused for a register, which is how the site was pinned.

`26357b3` fixes that arm and the run leaves TLS init: it now stops one body later, in
`__set_thread_area`, on the first instruction of that body:

```text
maabar: __set_thread_area refused word 0xd51bd040 at +0 (guest 0x265270): unsupported ARM64 instruction 0xd51bd040 at code offset 0
```

That word occurs once in the image and its class is bits 31..21 = `11010101000`. Unlike the
data-processing walls before it, this is a write to a system register - the guest setting its own
thread pointer - and the engine's context already carries a thread pointer that the emulator fills
at entry. So the fix is not a decode but a decision about state: accept the write, keep it where the
context keeps the thread pointer, and return what the guest last wrote when the read form comes.

`e4b99da` does that, and the run reaches libc's init and stops on a call the emulator did not know:

```text
maabar: unimplemented supervisor call 96 at svc #0 in __init_tp+0x1c at 0x25e4c4
```

96 is `set_tid_address` in the asm-generic table this ABI uses. The table had 218, which is
`set_tid_address` on x86_64 and `request_key` here, and the fixture carried the same wrong number, so
the table and the fixture agreed with each other and disagreed with the guest - a test that could not
fail. It is fixed at `fe00b1b`: 96 answers, 218 refuses by number, and two unit tests pin both. With
it the run answers its first supervisor call and stops on an indirect branch, `BR` through X16 at code
offset 36.

`510476f` makes that branch dispatch, and the run goes as far as anything has tonight: ten call targets
translated, one answered call, and then a guest fault with no address.

```text
runtime translated 10 target(s), fault GuestFault
guest fault, address not located
x0 = 0x224710
```

The missing address is the engine boundary: its context carries `fault_address` and
`fault_address_valid`, and this fault arrives with the flag clear even after `6009909` stores the
return path's `X30` there, so the emulator falls back to its interpreter replay and that does not
reproduce a memory fault either. It says the address is not located rather than inventing one. `x0`
at the fault is `0x224710`, which is inside no mapped region - the read-only segment ends at
`0x214950` and the executable one begins at `0x224950` - so it is either a pointer the guest computed
wrongly or a register the dispatcher did not carry.

The step count tells the two address-less faults apart, and the emulator now keeps it (`Run::steps`,
what each entry used, summed from the engine's own countdown, since the engine resets the allowance
per entry). At this head the run uses **553 steps over two entries** against an allowance of
1,000,000 per entry: it is the fall-off-the-end guard, not the step budget. What would name the site
is the address the block was continuing at when the guard fired, or the body it was in; the
interpreter replay does not reproduce the fault at all - the reference interpreter runs the same
unit and returns a state rather than faulting - so the two backends disagree about this run, and
that disagreement is the finding. `5fe2379` does not change it: its `emit_invalid_branch_fault`
emits the fault with no address on purpose, and the emulator's `Run::chain_exit` will print the
address the day the engine puts one there.

`663fb56` adds a body-entry trace (`enable_trace`/`trace`, one null check per entry when off) and
`--trace N` prints it. For this image the trace names the path and the body the run died in:

```text
_start -> memcpy -> __copy_tls+0x78 -> __init_tls+0x194 -> __init_tp+0x4c ->
__init_tls+0x198 -> __init_libc+0x10c -> __libc_start_main+0x2c ->
libc_start_main_stage2 -> __libc_start_init
```

`__libc_start_init` is 64 bytes and its job is to call the init array, through `blr x0` at
`0x25e3d8`. Translated on its own the half the loader makes after the `bl` refuses with
`indirect call BLR through X0 at code offset 20`; the run does not report that refusal, it reports a
guest fault with no address. A `blr` that is refused alone and fatal inside a unit was the difference
to chase, and `23f84a8` closes it: the `blr` stores the next instruction's address in `X30` and hands
the register to the dispatcher.

With that, musl's startup runs. `__libc_start_init` calls the init array, and the run stops inside the
program's own `main`:

```text
maabar: main refused word 0x93407c02 at +12 (guest 0x224b64): unsupported ARM64 instruction 0x93407c02 at code offset 12
```

That word is the one the census has carried all night as "0x93407c02, first at 0x224b64, in main" -
class `10010011010`, data processing (immediate), 97 words in the image. The remaining decode work is
now between the run and the guest's own first statement rather than between it and libc.

`6a042f8` lowers the extend forms, main runs, and the run leaves it for the std runtime's lazy
initialisation, where it stops on the image's first atomic:

```text
maabar: __aarch64_cas8_relax refused word 0xc8a07c41 at +12 (guest 0x26d0c4): unsupported ARM64 instruction 0xc8a07c41 at code offset 12
```

That word is the only member of its class in the image - bits 31..21 = `11001000101`, one word, one
site. It is a compare-and-swap of eight bytes in a process with one thread, so there is no contention
to model: either the compare matches and the swap happens, or the register reads back what was there.

`422e431` lowers it, and the run goes one body further and then leaves translated code at an address
that is not in the image:

```text
the chain left translated code at 0x40
guest fault, address not located, after 647 step(s)
```

The CAS returned to `0x240c58`, the instruction after the call, so the call and the return both
worked. The body executing then is `0x240c58`: sixteen instructions ending in a `bl` at `0x240c94`,
with no return and no indirect branch in it, so the `0x40` came from inside its unit. `0x40` is 64 and
is in no region of this image. The one arithmetic that would have explained it - a `blr` storing a
body-relative next instruction - does not hold: no body the trace entered has a `blr` at offset
`0x3c`, and `lang_start_internal`'s two are at offsets `0x398` and `0x4d0`.

The register file says what it is: **the stack pointer is zero**. The emulator prints `X0..=X30`, `SP`
and the thread pointer when a guest fault stops a run, and at this one `SP = 0` while `X29 =
0x7ffeffffff50`, a real stack address. `lang_start_internal`'s prologue is `sub sp, sp, #0x140` at
`0x240bc8` and `add x29, sp, #0xe0` at `0x240be4`, so the stack pointer was real at `0x240be4`; by
`0x240c70`, where the guest computes `add x26, sp, #0x30` and gets `0x30`, it is zero. The only call
between those two points is the `bl` at `0x240c54` to `__aarch64_cas8_relax`, which the trace shows
entered and returned. So the fault is a data access at `0 + 0x40`, and what is wrong is what a call
does to `SP`, not what the CAS wrote back.

The stack pointer at each entry into the engine localises it (`Run::sp_by_entry`):

```text
entry 0: sp 0x7fff00000000 -> 0x7ffefffffe10
entry 1: sp 0x7ffefffffe10 -> 0x0
```

The loss is inside the second entry, which carries the whole chain from the syscall return in
`__init_tp` through `main` and `lang_start_internal`. The emulator cannot see inside it: one
dispatcher entry carries a unit, and this unit chains sixteen bodies for two entries, so a sample
"just before the `bl` at `0x240c54`" has no place to live on this side. Entered directly,
`lang_start_internal` keeps its stack pointer (`0x7fff00000000 -> 0x7ffefffffec0`), so that unit
alone does not zero it. Recording `SP` in the engine's body-entry trace, or a way to stop at a body
and read the context, would turn the four-point question into one run.

`--peek ADDRESS` reads eight bytes of guest memory when a run ends, and it settles the CAS: the slot
at `0x28fa88` went from zero to one, so the compare matched and the store landed. `tests/stack_pointer.rs`
now proves the same thing without the image: a balanced `sub sp` / `add sp` returns the stack pointer
unchanged, and `0xc8a07c41` leaves it unchanged on both the matching and the missing compare, storing
only on the match. So the CAS is not the mechanism, and the candidates that remain are the frame
arithmetic at `0x26d0e8` onwards - one `sub sp, sp, #0x40` and four `add sp, sp, #0x40` - and anything
else in the chain that the sixteen-entry SP sample will name.

The trace now carries the stack pointer at each body entry (engine `0f7b102`, the field landed in
`c159343`). The sixteen entries of the real-image run, address and SP in order:

```
0x224950 sp=0x7fff00000000   0x2649a0 sp=0x7ffefffffde0   0x25e584 sp=0x7ffefffffde0
0x25e74c sp=0x7ffefffffe30   0x25e4c8 sp=0x7ffefffffe10   0x25e750 sp=0x7ffefffffe30
0x25e2e0 sp=0x7ffefffffe40   0x25e454 sp=0x7ffeffffffd0   0x25e3ec sp=0x7fff00000000
0x224a10 sp=0x7ffeffffffb0   0x25e3dc sp=0x7ffeffffffb0   0x25e414 sp=0x7ffeffffffd0
0x224b58 sp=0x7ffeffffffd0   0x240bc8 sp=0x7ffeffffffb0   0x26d0b8 sp=0x7ffefffffe70
0x240c58 sp=0x0000000000000000
```

The boundary is between the fifteenth and the sixteenth: the atomic helper at `0x26d0b8` is entered on
`0x7ffefffffe70`, and the code after its call, at `0x240c58`, is entered on zero. That body has no word
that writes the stack pointer, and the controlled test of its compare-and-swap leaves the stack pointer
alone, so the loss is not in a guest instruction: it is between the helper's `ret` and the dispatcher's
next entry. ### The cause of the zero stack pointer, found on `0f7b102`

Two engine faults meet in one word. The first is the decode: `0xc85f7c40` at `0x26d0d0` is `ldxr x0, [x2]`,
the load half of a load-exclusive/store-exclusive pair, and the engine's mask for `CompareAndSwap` does not
look at bits 23:21, so it swallows the load-exclusive group and decodes the word as a compare-and-swap with
`Rs = 31`. The second is the lowering: the engine's frame keeps the guest stack pointer at
`SP_OFFSET = GUEST_REGISTERS * 8 = 31 * 8 = 248`, `register_offset(index)` is `index * 8`, so
`register_offset(31)` *is* `SP_OFFSET`, and `lower_compare_and_swap` special-cases `rn == 31` for the base
address but uses `register_offset(rs)` raw. The lowering therefore compares the slot against the stack pointer, mismatches, and the mismatch path's
`store_frame(register_offset(rs), RAX)` writes the loaded word into the stack pointer slot. That is the zero, and the register file agrees with it: `x0 = x16 = 0` makes the compare at
`0x26d0d4` equal, `0xc8117c41` then stores `x1 = 1` (the `peek 0x28fa88 = 0x1`), `cbnz w17` leaves the
loop with `x17 = 0`, and the dispatcher enters `0x240c58` with `SP = 0`.

`tests/stack_pointer.rs` carries the reproduction as two tests over `0xc85f7c40` and `0xc89f7c41`. They are
red on `0f7b102` and are marked `#[ignore]` with that reason so the suite stays green; the ignore comes off
when the engine fix lands. What the image needs next is `ldxr`/`stxr`: `0x26d0d0` is the first half of a
compare-exchange loop, so the run will not stop at the atomic once they decode - the wall moves on to
whatever that loop's body does. The three tests that passed before them used the image's *other* CAS word,
`0xc8a07c41`, whose `Rs` is 0 - two words away from the one that breaks.

### Dead end closed: the argument block does not carry the region end

Every value in the entry block was dumped in hex on `ff2bfc9`: `argc` 1, `argv[0]` at `+0x8` pointing at
the name, the `argv` and `envp` terminators, eleven `auxv` pairs (`AT_PHDR` `0x200040`, `AT_PHENT` `0x38`,
`AT_PHNUM` 9, `AT_PAGESZ` `0x1000`, `AT_BASE` 0, `AT_FLAGS` 0, `AT_ENTRY` `0x224950`, `AT_HWCAP` 0,
`AT_SECURE` 0, `AT_RANDOM` `0x7fff000000e8`, `AT_EXECFN` `0x7fff000000e0`), `AT_NULL`, the name `maabar` and
sixteen random bytes. None of them is the end of the mapped arguments region, and `AT_PAGESZ` only
coincides numerically at one page - at eight pages the fault moved to `stack_top + 0x8006` while
`AT_PAGESZ` stayed `0x1000`. The number the guest walks to is the amount of memory mapped, which nothing
handed to the guest carries. Do not re-open this.

### Two dead ends closed, and one run made repeatable

- **The argument block does not carry the region end.** Every value was dumped in hex; none is the end of
  the mapped arguments region, and `AT_PAGESZ` only coincides with it at one page - at eight pages the
  fault moved to `stack_top + 0x8006` while `AT_PAGESZ` stayed `0x1000`.
- **The auxiliary-vector walk is not skipped.** Its stores land: `libc.auxv[AT_PHDR]` at
  `0x7ffefffffeb8` holds `0x200040` and `libc.auxv[AT_PHENT]` holds `0x38`. The only branch that could skip
  it is the `envp` loop's `cbnz` at `0x25e21c`, which can only skip itself.
- **`AT_RANDOM` is fixed.** It was read from `/dev/urandom` on every run, and two runs of the same image at
  the same head differed by five steps and one supervisor call. It is now the constant `maabar-guest-see`,
  and three consecutive runs give the same summary line: `fault_address=0x7fff00001006 steps=3824
  translations=19 entries=5 syscalls=4`. `getrandom` (278) now draws from a fixed
  seed too - a xorshift stream from `GETRANDOM_SEED` - so no run of this emulator reads the host's
  randomness, and two runs give the same summary line.

The path list I reported at `422e431` - seven refused words in five classes between `main` and `write` -
has been superseded by the delivery agent's decoding: `0x88dffd08` is `ldar w8, [x8]` and `0x089ffd28` is
`stlrb w8, [x9]`, acquire and release single-register forms rather than read-modify-write, both now
implemented. Of the five classes only the SIMD move-immediate `0x6f00e400` remains. There was never a
single-structure load on that path.

The fault itself is `str x8, [sp, #64]` at `0x240c80` (guest address `0x40`), and `add x26,
sp, #48` two words earlier at `0x240c70` leaves `x26 = 0x30`, which is what a zero stack pointer gives.

The stack is not zero at the entry stack pointer - a peek there reads 1 - so a test that reads the
stack is not a controlled read. Both CAS fixtures target a mapped data slot that the loader zero-fills. Census at this head: 4263 bodies, 74230 words, 2681 refused
(3.61%), 1496 distinct, 110 classes - against 2875 (3.87%) at `eed05d3`, 3485 (4.69%) at `4761edf`
and 5971 (8.04%) at `faee369`.

### The run reaches its own `write`, with a length the engine invented

The swap lowers and the guest gets as far as asking to write. It stops with
`write(1, 0x20170b, 0xffffffffffffff65)` answered `-14` (EFAULT) and then a `GuestFault` with no
address located, after 3433 steps, 130 translations, 14 entries and 13 syscalls, `out_bytes=0`. The
bytes at that buffer, read out of the image, are `68 65 6c 6c 6f 20 c0 01 0a 00`: nine bytes of
string and a terminator.

The length is not a miscomputed subtraction, it is a register read as the wrong thing. At
`memrchr_aligned+0xf0` the guest executes `sub x12, xzr, x9` (`0xcb0903ec`, Rn = 31, S clear, shifted
form) with x9 = 5, and the run leaves `sp - 5` in x12 instead of `-5`. That makes the backward scan's
lower bound a pointer, so its exit test `add x13, x12, x8; cmn x13, #1; b.ne` never fires, and the
scan walks 156 bytes down through the guest's stack until it finds a `0x0a` at offset -156 and
reports that index. The caller adds one and passes it as the length. The engine's decoder states the
rule wrongly in a comment at the shifted-register arm ("`Rn` is the stack pointer when it reads 31
here") and the lowerer follows it: `Sub` and `Add` read `sp_or_register_offset(rn)`. In the
shifted-register form a field of 31 is the zero register in every position; the stack pointer is
readable only in the extended-register form, and the immediate forms keep their stack-pointer
semantics.

### The reference interpreter is not an oracle for this image

At engine `38b14ff` the X31 refusals are gone and the interpreter stops on a word instead:
`0x293f4d14` at offset 60 of body `0x2270e4`, which the decoder has no arm for. That body is one the
run never enters - the translated run completes without it - so the oracle is still unit-granular:
it compiles every body at once and stops on code the run would never execute.

Earlier, at `24efc52`, `--interpret` refused `0x5ac00308` at code offset 228. That word is `rbit w8, w24`, and the whole
data-processing (1 source) group is missing from the shared decoder, so `RBIT`, `REV16`, `REV`,
`REV32`, `CLZ` and `CLS` are missing with it. The refusal is at compile time rather than at
execution: the interpreter will not compile a unit that contains such a word anywhere, whether or
not the run would reach it. That is why there is no differential check for what the translator does
after it, and it is the gap that would have caught the rule above in a minute.

### The image runs to its own exit, and what that exit means

At engine `7b98529` the real image runs from `_start` to `exit_group` and prints on the way: nine
bytes, `hello 27\n`, `out_bytes=9`, 3552 steps, 219 translations, 15 entries, 15 syscalls. It
answers 215 (`munmap`) by unmapping exactly the page it wrote out of, and then asks to exit with
status 3.

The status is the program's own: `mov w0, #3` (`0x52800060`) at `0x224b50`, inside `hello::main` at
`0x224b08`, four instructions before its return. It is a literal in the image, not an error path and
not a swallowed status. The DWARF line table has no entry for `hello::main`, so the source line is
not recoverable from the image; the instruction and the address are.

There is no `qemu-aarch64` in this environment, so a kernel implementation is not available as an
oracle. That is a known absence, and it is the one thing that would make the remaining correctness
questions cheap.

### `mmap` and `munmap`: modelled, and approximated

Modelled: `MAP_ANONYMOUS` with a zero offset and a nonzero length; the length rounded up to whole
pages; a hint honoured when it is page-aligned and fits; `MAP_FIXED` replacing the range it lands on;
a hint that cannot be honoured falling back to another address; `munmap` splitting a region and
leaving a real hole, refusing a range that is not fully mapped, and refusing an unaligned or empty
one with `EINVAL`.

Approximated, in the order of what it costs:

- **The protection argument is ignored.** A guest that maps `PROT_NONE` and expects a fault does not
  get one. Guard pages are the case that bites: a stack overflow that should trap instead scribbles
  silently, and the damage shows up hours later as a corrupted value rather than as a fault at the
  right address.
- `MAP_PRIVATE` and `MAP_SHARED` are not distinguished, because nothing is shared.
- A file-backed mapping is refused with `EINVAL` rather than answered, because there is no file.
- `mapping_top` only moves down, so an address freed by `munmap` is not reused by a later unhinted
  `mmap`.

### The divergence report, and the one line it produces

`--diverge` replays the last body the run entered on both paths. On the real image at `7b98529` it
reports:

```text
divergence in body 0x25e904 at instruction 0: pc 0x25e904 word 0x2a1303e0
  x30: translated 0x0 interpreted 0x25e904
```

`0x2a1303e0` is `orr w0, wzr, w19`, which writes `w0` and not `x30`. The engine's
`first_divergence_against` seeds both sides from the same `BodySnapshot` registers (runtime.rs:197),
so the two sides enter the body in identical states by construction and the difference has to come
from the step itself. The one asymmetry is that the translated side is stepped through
`TranslationRuntime::call`, which is a unit call and can set the link register, while the interpreter
side is a single step. That is the current reading and it is not yet confirmed by a measurement: the
check to make when the reference interpreter can compile the image again is whether the translated
single step leaves `x30` at zero when the guest's own `x30` was not.

Until then, a divergence at instruction 0 in `x30` alone should be read as a statement about the
harness's call convention rather than about the guest, and not as evidence that the two backends
disagree about an instruction.

### The image prints `hello 55`, and how the number got there

At engine `ab148b0` the run and a kernel write the same nine bytes: `hello 55\n`, exit 3, 3552
steps, 212 translations, 15 entries, 15 syscalls. The number was `27` until the `extr` fix, and the
record now says how it moved rather than only that it did.

`EXTR` concatenates `Xn:Xm` with `Xn` as the high half, so `extr x10, x10, x12, #1` with x10 = 0 and
x12 = 0x38 is 0x1c. The lowering emitted `shrd` with `rn` in the low slot, which computes the mirror
of that and gave 0. `ror` is `extr Xd, Xn, Xn, #lsb`, both slots the same register, so every
ROR-shaped test in the tree passed with the halves exchanged; the test that fails is two different
registers with a non-zero low half.

### The oracle, and why the wrong number survived a night of green runs

`qemu-aarch64` 7.2.0 from `multiarch/qemu-user-static` release `v7.2.0-1` is a real kernel
implementation in user space, and it is the release the engine's CI pins for its randomized corpus -
so a run compared against it and the corpus are judged by the same implementation. It is a download,
not an installed tool: `https://github.com/multiarch/qemu-user-static/releases/download/v7.2.0-1/qemu-aarch64-static.tar.gz`.
Its answer for the real image is `hello 55\n` and exit 3, stable across runs and unchanged by argv or
environment. Ours is `hello 27\n` and exit 3, and the difference is `extr` with its two source
registers exchanged in the lowering: `extr x10, x10, x12, #1` with x10 = 0 and x12 = 0x38 gives 0x1c
and we give 0.

The lesson is not the bug, it is why every gate we had stayed green while the output was wrong. Three
times tonight a defect escaped because the test around it could not fail:

- the refusal fixtures asserted a closed gap, so they passed whatever the run did;
- a stack-pointer fixture whose stack pointer is zero cannot tell `xzr` from `sp`;
- and `ror` is `extr Xd, Xn, Xn, #lsb`, both slots the same register, so every ROR-shaped test
  passes with the two halves swapped - which is exactly the shape of this bug.

The corpus meant to catch that last class had the same misreading baked into its own reference
models, so it agreed with the translator all the way: two independent opinions, both of which were
ours. That is the argument for keeping the qemu comparison in the tree as a correctness check that
is separate from the consistency record, which is what `crates/maabar-tests/tests/golden.rs` now
does - one test against our record, one against the kernel.

A golden record does not help with any of the three: it holds our behaviour still, and our behaviour
was wrong. Only an implementation that is not ours catches this class, which is why the qemu
comparison belongs in the record as a correctness check and not as a convenience.

### Where the night ends, in the terms a stranger needs

- The run is correct against `qemu-aarch64` 7.2.0 for the real image: `hello 55\n`, exit 3, no fault.
- The gate has three lines and they answer different questions: our run against our record
  (consistency), our run against the kernel (correctness), our record against the kernel (how far
  behind our own gate was). The third is not automated yet - it is read from the two files - and
  that is the one line still owed.
- The reference interpreter still cannot compile the image: it stops on an FP move, `0x9e660008` at
  code offset 12, so the backend differential remains closed and qemu is the oracle.
- `PROT_NONE` is still unenforced, and it is the one known divergence left that can corrupt silently
  rather than stop loudly: a guest that maps a guard page and overflows into it will scribble instead
  of trapping.

## What is next, in order

1. **The pair decode, then whatever the run hits next.** The image stops on the first word the engine
   cannot decode, so each batch buys exactly the distance to the next one, and
   `scripts/probe-real-image.sh` names it in one command.
2. **The calls the run has not reached yet.** The startup path's calls are audited in
   `docs/IMAGE.md`. `tgkill` is the one that refuses by number, deliberately: there is no signal
   delivery here to promise.
3. **Then the pin moves and this branch merges.** `main` stays where it is until the image prints, so
   that it never claims more than it does.

## Waiting on the engine

The site of the fall-off-the-end guard. The indirect branch is carried and the run executes 553
instructions before it stops, so what is missing is not an address the engine saw but the body whose
end the block ran past. Either the guard carrying the body's address, or a way to see which bodies a
run entered, would name the line.

The `ADR`, extended-register `ADD` and integer load/store batches are closed. The entry-SP setter
exists, so the entry block can go back inside the stack when someone spends the hour on it: the
change is to place the block at `stack_top - ENTRY_BLOCK_SIZE` again, set the memory's stack pointer
to the block, and keep the invariant test (`space.stack_pointer() == space.memory().stack_pointer()`)
as it is.

## The census, and the command that keeps it current

`scripts/probe-real-image.sh [image]` prints the census and then where the run stops, so one command
answers "how far does it get now" after every engine change. On `26357b3`:

```text
4263 bodies, 74230 words, 2645 refused (3.56%), 1471 distinct word(s), 110 class(es)
  1133  data processing (immediate)
   536  data processing (SIMD and FP)
   454  data processing (register)
   403  loads and stores
    71  branch, exception or system
    37  data processing (register), register X31
    11  unallocated or reserved
```

A word in a body can be a literal pool rather than an instruction, so the census is a list of
candidate walls, not a proof of them: the run is what decides. What a run costs at this head - the
layout, run and census times, and the counts the emulator keeps - is in `docs/IMAGE.md`, measured by
`scripts/measure-image.sh`.

## How far the real image gets

`_start` completes, the argument block is read, `__libc_start_main` and `__init_libc` are entered,
`memset` runs to the end of its loop, `static_init_tls` finishes, `__set_thread_area` writes the
thread pointer, `__init_tp` gets its `set_tid_address` answered, `__libc_start_init` calls the init
array through a register, `main` runs, `lang_start_internal` calls the image's first atomic and gets
its answer, and the chain then leaves translated code at `0x40` after 647 executed instructions.
Nothing has printed anything yet.

## Not claimed

**A refusal is attributed only as far as the engine's error goes.** An unsupported instruction names its word, and the word identifies its bodies, so the report names the body and the guest address. An unsupported register and a call through a register name only a byte offset, which matches every body long enough to hold it - thousands in this image - so the report gives the offset and says the engine named no body rather than naming the first body in the list. The fix belongs on the engine side: an error carrying the body's address, or the instruction's guest address, would let both sides stop guessing.

The emulator answers the calls in the table above and no others; no path names anything here, so
`openat` is `ENOENT` for every path and `read` is end of file, and there is no page table, no
threads, and a call through a bare register is refused by design. The argument block's `envp` is
empty: the emulator does not pass the caller's environment and does not pretend to. The engine reports the kind and the immediate of an exception but not its address, so the
emulator identifies which supervisor call ran by matching the word and, when several bodies carry it,
by replaying the chain from the entry state with a marker on each candidate.

**A body cannot be split where the code branches across the split, and the engine carries the
target instead.** A resume has to enter at the instruction after a supervisor call, and the engine
enters only a body start, so bodies are split there. A branch whose target lies past such a split
cannot be given a body start of its own without changing what branches do: with bodies starting at
every direct branch target the backend refuses it (`branch target address ... was not emitted`), and
with bodies also ending after every direct branch the fallthrough runs off the end of its body and
the run stops with a guest fault. So the loader splits only where the code leaves and comes back, and
a target that sits inside a body is the engine's to carry.

**Where that stands.** Barzek `4761edf` closes the case. Its reachability worklist starts from the
body's first instruction and from every instruction a branch in the unit names, the same set the
leader test consults, so a target that is a leader becomes a block start even when the body holding
it starts somewhere else. Fixtures `branch_into_body_32` and `branch_into_body_64` jump over a
supervisor call to an address four bytes past the start of the body on the other side and exit 5.
Fixture `branch_after_branch` is the shape only the seeding fixes: the body holding the target starts
at an unconditional branch, so walking forward from that body's first instruction never arrives at
the target, and the only way in is the branch from the other side of the supervisor call. It was
refused at `a606974` with `branch target address 0x21019c was not emitted` and exits 5 at `4761edf`.
`syscalls_poll` runs to the end at `4761edf`: three `ppoll` answers and the exit, status 0.

The image's stop is a decode refusal and nothing else. `4761edf` changed nothing about it - the same
word at the same address, and the census identical - because that fix moves which block starts are
emitted, not which words decode. `718a18c` does move it, seven instructions, and the wall is now the
one named above.

Bodies are finer than the image's symbol table - one per function, cut again after every call and
every exception - because the engine enters only an address the code map names as a body. A branch
into the middle of a body is the engine's to carry, and it does: see the fixtures above.

## Engine pin: maabar-pin-4

`Cargo.toml` pins `tag = "maabar-pin-4"`, the annotated tag `eda52095f19ac946dc479a91b7fd6638f2132a96`
over commit `a4f2dbb88644fb210d68d4be309b1adabb5deccc`. It carries `UDF`-as-trap (#347,
`f8eda6d`) and the zero-word FDE trim (#346, `caecee43`).

What that changed, measured at this head:

- `hello-etexec` and `hello-pie` both print `hello from arm64` and exit 42. They used to stop
  in `__set_thread_area` on the word `0x00000000` at `+12` - an FDE extent that ran into
  alignment padding, which now decodes as `UDF` and traps instead of refusing the body.
- `hello-nosym` stops at `CannotResume { address: 0x1010908 }`. The static walk gets it
  eight instructions past the call at `0x1010888`; what it needs there is the address only
  the runtime knows, which is the case lazy discovery at the refusal site exists for.
- Two fixture tests moved with the pin, both with the reason written beside them: the
  unreached-body translation count is 8 rather than 4 (a body is now split at a conditional
  branch's fall-through when the target leaves it, so each reached target is two units), and
  the refused-word fixture is ignored because its word is `UDF #0`, which is no longer
  refused.
## Measuring a hung run in this environment

- `strace -c -p <pid>` cannot be used here. Attaching is refused with `ptrace(PTRACE_SEIZE,
  ...): Operation not permitted`, because `/proc/sys/kernel/yama/ptrace_scope` forbids a
  process from tracing a sibling it did not start. This is a limit of the environment, not of
  strace: `strace ./target/debug/maabar ...` works, because strace starts the process itself.
  A census of an already-running emulator therefore has to come from inside the emulator, not
  from the operating system.
- Reading `/proc/<pid>/status`, `/proc/<pid>/wchan` and `/proc/<pid>/stat` still works, and
  those are what separated a spinning guest from a blocked one.
- `cargo` in this checkout lives at `~/.cargo/bin` and is not on `PATH` in a non-login shell.

## A placeholder that reads as data

`ls -l` runs end to end now (engine `b2d76f89e31e`, 33 syscalls, exit 0) and the data it prints
is wrong. That is a better place to be than a refusal: a wrong answer is a bug in the model, a
refusal is a hole in the subset.

`fill_stat` (`crates/maabar-core/src/syscall.rs:3856`) answers three fields with constants:
`st_mode` is `S_IFREG | 0o666` for every file in the tree, `st_uid` and `st_gid` are
`u32::MAX`, `st_nlink` is `1`, and no time field is written at all, so mtime formats as
midnight. The offsets are right; the values are placeholders.

A placeholder is worse than a refusal. A refusal says "I do not know". `0666` says "I know, and
the answer is 0666" - and `-rw-rw-rw-` on every file is the kind of wrong that makes someone
stop trusting the rest of the line.

An audit of the syscall layer for other constants used as answers found the rest are genuine:
`Ok(()) => 0` is a success return, `mem_unit: 1` is what the auxiliary vector says, and the
`u32::MAX` pair and `0o666` are the only placeholders. Anything added from here that answers
with a constant should say in a comment why the constant is the answer.

## Four applets run to their own end

Measured on the pinned busybox with the engine at `b2d76f89` (SMULH and LDPSW in), root
holding a subdirectory and two files:

| applet | exit | syscalls | bytes out |
|---|---|---|---|
| `ls -lR /` | 0 | 42 | 215 |
| `wc -l /top.txt` | 0 | 26 | 11 |
| `du /` | 0 | 35 | 11 |
| `find /` | 0 | 36 | 27 |
| `cat /top.txt` | 1 | stopped at syscall 71 (`sendfile`) | 0 |

The earlier milestone - `ls /` completing - was a real program running to completion on the
smallest possible directory. With the discovery bound at 256 and stat answering the file's own
fields, four applets now run to completion on a directory with a subdirectory in it.

## A census sorted by count points at the wrong work

`refused_words` on the pinned busybox at the same engine refuses 404 of 356,715 executable
words (down from 423 before SMULH and LDPSW). The two largest classes are **SVE** -
`st1b`, `ld1b`, `ptrue`, `whilelo`, 175 words between them - and SVE is a project rather than a
slice. It is also mostly literal-pool population: those words are in the image, not on the path
of anything that runs.

Twice now the census has named the wrong next thing and a real program has named the right one:
LDPSW came from `busybox ls -l` refusing at `0x488460`, and `sendfile` comes from
`busybox cat` refusing at syscall 71. **The rule: choose the next slice from a program that
stops, and use the census only to explain why the word it stopped on is refused.**

## A named table is a second copy of a fact

`sendfile` was implemented in the emulator's table and not in the fixture header's, and
`the_fixture_header_and_the_emulator_agree_on_every_syscall_number` failed in CI rather than in
a run. That is the second time tonight a table and its partner disagreed: the first was an
instruction-form mask that named one family and matched another.

Both were caught by a check and neither by a test that ran a program, which is the point. **A
named table is a second copy of a fact, and every second copy needs a check that compares it to
the first.** When adding an entry to one, the question is not "does the program work" but "which
other list says this too".

And a constant that only the text scan can see is a third copy: `SYS_SENDFILE` was added to the
fixture header and the header is also included as code by `guest_abi`, where an unread constant is
a dead-code warning. It is now read by name in that test and compared with the emulator's number,
so the header's value is checked rather than merely listed - a header that named the call at a
different number would fail, which the text scan alone could not catch.

## The applet sweep: where each one stops

Root holding a subdirectory and three files, pinned busybox, engine `44b68c7f0872` unless
noted. `exit=0` means the applet ran to its own end.

| applet | result |
|---|---|
| `ls -l`, `ls -lR`, `ls -la` | complete (`-la` needs the engine with SMULH, `34bd018`) |
| `head`, `tail`, `sort`, `grep` | complete |
| `cp`, `mkdir`, `cat` | complete (`cat` after `sendfile`) |
| `rm` | complete after `faccessat` |
| `du`, `find`, `wc`, `stat` | complete (`stat` needs the SMULH engine) |
| `ln` | stops: syscall 37 `linkat`, refused by name |
| `df` | exit 1 - completes with a non-zero status, not a refusal; it needs a mount table the model does not have (see below) |
| `readlink` | exit 1 - completes with a non-zero status |

This table is the map of what is left: every row that completes is a program that ran to its
own end, and every row that stops names the syscall or instruction to write next.

## 2 January 2027, 06:50: the discovery record, and two numbers that are not accounted for

Discovery state is per runtime as of `fe9af83`. `MapRecord` holds the map's segments and the
addresses this run has discovered, and a run's record travels with the runtime it dispatches
from; a fork's child builds its record from the map `code_map` returns for the child. Before
that, `segments`, `discovered` and the mirror inside `insert_into_map` were shared across the
fork, so a body inserted for the child was recorded as done for the parent, whose runtime
never received it and asked for that address for ever. A discovery is also one body now
(`body_containing`) rather than the closure `entry_following_bodies` returned.

`busybox stat /` on the pinned image, debug build, `--max-seconds 90`, three runs on the
machine this was measured on (not the machine behind the 57.6 s figure in the notes - a
number is only comparable against the same machine, and the baseline here is `f353778`
measured beside it):

```
f353778   40.728 s, 41.670 s, 42.06 s   20 discoveries
fe9af83   28.833 s, 28.546 s, 28.55 s   36 discoveries
```

Two numbers were written here as open. One is now closed as noise and the other stands:

- the engine is entered 117 times before and 81 after, the same number in every run of each
  binary, which is what fewer and larger bodies should look like;
- steps were written down as 39463 before and 39414 after and called unexplained. They are
  not evidence of anything: the *same* binary on the same command gives 39463 and 39420, so
  the step count is not deterministic run to run on this image and moves by about 43. The
  before/after difference of 49 sits inside that band.

What is deterministic and does hold: the 26 syscall calls, in the same order with the same
arguments, and the 293 bytes of guest output. That is the statement about behaviour, and it
is stronger than a step count that moves on its own.

![busybox stat / before and after, with the gate](evidence/2027-01-02-stat-discovery-fe9af83.png)

The image is the run at `fe9af83`, which is the code in this tree; `4d29aa4` on top of it is
this section and the image itself.

## 2 January 2027, 07:35: `busybox stat /` prints a garbled Device/Inode line

Reproduced at `201e5cd` with the pinned image:

```
$ maabar /tmp/busybox-arm64 --root /tmp/root1 --max-seconds 90 --guest-output \
        --arg-string busybox --arg-string stat --arg-string /
  File: /
  Size: 4096      	Blocks: 8          IO Block: 4096   directory
Device: fe00h/NULdd	Inode: %65024d	Inode: NUL8522      2
Access: (0755/drwxr-xr-x)  Uid: ( 1000/ UNKNOWN)   Gid: ( 1000/ UNKNOWN)
```

The intended format is busybox 1.35 `coreutils/stat.c:723`:
`"Device: %llxh/%llud\tInode: %-10llu Links: %-5lu"`.

What the bytes say: the decimal device number (65024 = 0xFE00, the same device the `fe00h`
on that line is) appears *inside the format text* where `%-10llu` was, a NUL byte stands
where the `62` of `%llud` belongs, and the `Inode:` label appears twice. That is the format
pointer and the argument slots out of step - printf reading part of its own format as data -
not a number formatted wrongly. The shape to test is a variadic call whose width argument is
preceded by a wide integer.

Two limits on the oracles, both measured, and neither is a plan:

- `--interpret` cannot run this image: it refuses `ret x15` (`0xd65f01e0`) at code offset 4.
  The gap is in the engine's decoder, not in this repository: at `38ab23c6`,
  `translation-core/src/arm64.rs` matches `RET X30` only and returns `UnsupportedInstruction`
  for `ret xN` with N != 30. So the first piece is an engine change (a `Return { register }`
  form, a Barzek PR) and a pin bump here, before any case can be asserted against the
  interpreter.
- `--diverge` runs `stat /` to its own end and reports no divergence, and that is expected
  rather than informative: `DivergenceReport` is built from the snapshot of the **last** body
  the run entered (`exec.rs`, `divergence`), replayed for up to `DIVERGENCE_INSTRUCTIONS`.
  A defect inside printf is long past by then, so this oracle cannot see it. Comparing every
  body entered, not the last, is a change in its own right.

### Candidate oracle: compare every body entered, not the last

Recorded as a candidate, not a decision, so the reasons travel with it.

`--diverge` today builds one `DivergenceReport` from the snapshot of the last body the run
entered. The candidate is to snapshot every entry and replay each body as it runs, reporting
the first entry whose translated path and interpreter replay disagree.

Why it is attractive: the disagreement would be localised to one body at one entry with the
state it was entered with, which is what a report about "this instruction ran differently"
needs, and it would not depend on a defect happening to survive to the end of the run.

Why it is not chosen yet, and the correction to an earlier reading of it: it does **not**
avoid needing a second implementation. The replay is the engine's interpreter, so every
instruction in the compared body has to decode there - `ret xN` still refuses, and a body
containing it would report a divergence that is the interpreter's gap rather than the
translator's bug. What it narrows is how much of the image the interpreter must support:
the bodies actually compared, instead of the whole program as `--interpret` needs. It also
costs a replay per entry - 81 entries on `busybox stat /` - so the price has to be measured
before it is adopted.

Neither oracle is free, and the interpreter is the one that has to exist either way: an
interpreter that reproduces the same 293 bytes as the translated run is a reference before it
is allowed to disagree.

## 2 January 2027, 08:41: the piped-status rule, and where it has landed

`AGENTS.md` gained one fleet rule: a command whose output is piped reports the pipe's status,
not its own, so `cargo build 2>&1 | tail -2 && git commit` lands a commit on a red build -
which it did here today, with a help string that did not compile.

The rule is one bullet, so the bullet is what has to match across the repositories that carry
the list, not the file. The four files were not one hash before the change and are not now
(`main` before: Maabar `b0986b09` minus the bullet, Barzek `88910a6c`, OneOS `e736adfd`,
barzek-blood `862fa9cb`): Maabar carries extra sections and puts the hash paragraph in the
middle, Barzek has it at the end.

**One of the four carries it on `main`.** The other three are in pull requests, and the hash
below is what each file will be once its change lands - read it from the branch, not from
`main`:

```
                    on main now   after the change   where it is
Maabar               b0986b09      b0986b09           main, merged as #50 (6d0adae)
Barzek               88910a6c      15b85164           branch docs/pipe-rule, commit e64aa6b
OneOS                e736adfd      0c7b121f           pull request #27, commit 5e3bd88
barzek-blood         862fa9cb      68d30e4c           pull request #75, commit 8490e44
```

Each of those four is a `sha256sum` of the file, taken on 2 January 2027 between 08:30 and
08:41. A reader can check both halves of this table: the `main` column against each repository
now, the other against the branch named beside it.

OneOS has a single `main` (`6a9ed89`, and `git ls-remote` shows nothing else that could be it).
A bundle offered for it declared that same `6a9ed89` as its parent and then carried a tree with
429 files missing and 92 exec bits flipped - 522 files changed, 85117 deletions, one insertion -
because it was built in a filtered working copy rather than in a second `main`. Applying it
would have deleted the guest runtime to add one line. The rule was made by hand against the real
tree instead, and the hash above is a hash of that file.

## 2 January 2027, 10:44: the comparison's blind spot, and the method that closes it

The every-body comparison run at `dc6f876` (with the ASR carry fix) reports **no divergence
over 9,868 instructions in 4,096 entries, 766 of them stopped at their first store** - and
`busybox stat /` still prints the garbled `Device:`/`Inode:` line, with the same 293 output
bytes as before the fix. So the printf defect is not in what the comparison covers, and the
766 store-skipped bodies are the only place it can be: a function that writes into a buffer
stops the walk at its first store by construction.

The method that closes it, decided rather than proposed: **one memory copy per body, both
paths run on their own copy for the whole body, and the comparison covers registers, sp,
flags and the bytes each side wrote.** That is one pair of copies per storing body instead of
one pair per instruction - which is what makes `first_divergence_against`'s per-instruction
approach unaffordable per entry and this one affordable - and it turns a register check into a
memory check, which is the half a store hides from the current walk.

Two requirements on its report, both learned the hard way today:

- the first disagreeing body comes with **both sides' bytes**, not a count: a count says there
  is a problem and the bytes say what it is;
- it states **how many bodies were compared this way and how many still cannot be**, because
  the coverage number has to stay honest as the method changes. The 766 falling to a smaller
  number is the next question, not a success.

## 2 January 2027, 11:56: the range filter, and what it did and did not clear

`--diverge` compares **the last body entered**, and the tail of a real run is a loop, so the
step ceiling always lands in the same body (`0x44a7c0` at every ceiling tried). That is why the
comparison now takes a range: `arm_snapshots_in(start, end)` in the engine keeps the entry
snapshot for entries inside it and `snapshots_taken()` reports how many matched - a filter that
matches nothing and one whose body agreed are the same silence otherwise.

With it, all eleven entries in the formatting window agree: `0x44a7c0`, `0x41b0cc`, `0x41a250`,
`0x41c1ac`, `0x41b090`, `0x41b0a8`, `0x41b0b8`, `0x41db04`, `0x41c180`, `0x41c198`, `0x41c1a8`
(`0x41b0c8` is not an entry; the body there starts at `0x41b0cc`).

**What that clears and what it does not.** `first_divergence_against` compares one straight run
from the entry, up to 512 instructions, and stops where control leaves the body. It does not
follow a call. So the eleven bodies are cleared for their own instructions and not for the work
they delegate, and the printf parsing that produces `%65024d` may well be in a callee.

The next instrument is a filter on the entry list the run already keeps: for each of these
entries, the bodies entered between it and its first call are its callees, and comparing those
is the same range filter applied to addresses the run recorded rather than a new engine feature.

## 2027-01-02 12:07 - the callees of the formatting chain agree, one by one

The range filter is live and was proven live before any agreement was believed: each run prints
`diverge: N entry snapshot(s) taken in the range`, and every run below printed N=1, so a range that
matched nothing cannot be read as an agreement.

Entries entered immediately before the loop body `0x44a7c0`, compared one at a time
(`MAABAR_DIVERGE_RANGE=<addr>:<addr+4>`, ceiling 60 s, same 39381 steps, exit 0, 293 output bytes):

| entry | snapshots | result |
| --- | --- | --- |
| 0x41b0cc | 1 | agree |
| 0x41b0d0 | 1 | agree |
| 0x41b0e0 | 1 | agree |
| 0x41b0e8 | 1 | agree |
| 0x41a264 | 1 | agree |
| 0x41a278 | 1 | agree |

Wider windows confirm the same neighbourhood is not hiding a divergence behind the last one taken:
`0x41b0a0:0x41b100` armed 7 snapshots and `0x41a240:0x41a290` armed 3; the last entry taken in each
window (0x41b0e8, 0x41a278) agreed.

So the translated side of the formatting chain is not where the wrong count comes from. The next
question is the interpreter's side of the same comparison, not another callee.

## 2027-01-02 12:26 - the formatter is never entered at a body boundary

Three scans over the recorded entry states, each one removing an assumption the previous one relied on:

- exact pointer 0x5970e3 in X0..X30: 0 of the recorded states.
- every register of every state, eight bytes read at that address, looking for a string starting
  "Devi": 0 hits. This one does not depend on my address being right.
- sp..sp+0x100 of the last 400 states, read from live memory at dump time: 0 hits. End-of-run
  memory, so a hit would have been evidence and a miss is weak evidence.

Then the capacity question, which is the one that decides whether the zeros mean anything:
`MAABAR_ENTRY_CAPACITY=400000` reports `entry-states: 4316 held, capacity 400000 evicting=false`.
The run records 4316 entry states in total, so the old 4096 was 220 short, and with all of them in
hand every scan still returns zero.

The format string address is not in doubt: an ELF scan of the image finds three "Device: " strings,
at 0x59269f ("Device: %s\n"), 0x5970e3 (stat's) and 0x5971b2 (statfs's).

So the formatter is never entered at a body boundary that the dispatcher records: the formatting
happens inside a block translated whole. No per-entry instrument can see the call. The next one is
per store - record the register file at the store that fills the output buffer, where the wrong
digits are already written and the argument is still in a register.

Retracted on the way here: an earlier note claimed record_snapshot fires per engine entry, so the
oracle could not see chained bodies. runtime.rs:1480 records per chained body; the claim came from
a comment in exec.rs about engine entries and was never checked against the runtime.

## 2 January 2027, 18:45: statfs answered, and why `df` still is not

`statfs` and `fstatfs` are answered as of `d91cb45` on `statfs-and-fstatfs`. The
numbers are the host's: the file model is a host directory, so its filesystem is
the guest's, and `statfs` of the resolved host path fills every field.

`df` is still not complete, and the missing thing is not the call. `busybox df`
prints its header and then `df: /proc/mounts: No such file or directory`;
`busybox df /`, which takes a path directly, prints `df: /: can't find mount
point` with the call answered. `df` asks the mount table where the filesystems
are, and the file model has no `/proc`. That is a file-model decision, not a
syscall gap: a synthetic `/proc/mounts` would be truthful enough on its own
terms, since the guest root really is a host directory, but building `/proc` so
one applet prints a table is a milestone of its own rather than a line in this
one.

`busybox stat -f /afile` is the statfs consumer that does reach the call:
`syscall statfs(0x7fff00000110, 0x7ffefffffc80, ...) -> 0x0`. It then ends on a
guest fault at `0x5daffe` with nothing printed, which is open. What is
established: with the call refused (no `--root`, so `ENOENT`) the applet prints
`stat: can't read file system information for '/afile': No such file or
directory` and exits 1, so the fault is downstream of a *successful* answer;
writing 88 bytes instead of 120 into the guest's structure changes nothing, so
the structure's length is not the cause; and `--peek` at `0x5daffe` reads mapped
memory holding a copy of the format text, so the address the fault names is
readable at end of run. The faulting body is `memcpy` entered with
`x0=0x5db040, x1=0x5daffe, x2=4`, and `x19` holds the same `0x5daffe`, which is
either a legal read the engine refused or a branch to a data address from a
pointer that should not hold one. `--interpret` cannot run the path yet: it
stops at an unsupported vector instruction, `0x6f079604`, at offset 188.

## 2 January 2027, 19:30: the guest address space, and the class it belongs to

Three defects tonight, across both engines, have been one thing: the bookkeeping
of the guest's address space, not the instructions that used it.

- Barzek's `resolve` required a whole access inside one region. A four-byte load
  at 0x5daffe had its bytes contiguous but split across the boundary between the
  image's last page and the heap's first, so it faulted with both halves mapped.
  The guest's `stat -f` died there. Reads and writes now fall back to one byte at
  a time when the span is not inside a single region.
- Maabar's `brk` grew the heap from the page after the old break, so the page the
  break stood in was never mapped - and the image's heap starts at 0x5dab28,
  which is not page-aligned, so the first growth promised the guest a page it had
  not mapped.
- The same evening, barzek-blood found a page handed to two owners by its brk and
  its mmap keeping separate accounts, and an mmap window that could walk onto its
  own stack.

The pattern is worth stating because it decides where to look next time: an
address-space defect does not present as an address-space defect. It presents as
an instruction bug - a wrong length, a garbled line, a fault inside memcpy - and
the instruction is usually correct. The questions that find it are the ones about
the mapping: is this access inside one region, did the growth map the page it
promised, and does the reader consult the same account the writer updated.

Two instruments came out of tonight and both are general: `MAABAR_FAULT_MAP=1`
reads at the fault address through the engine's own memory at the width the last
memory helper was asked for, and Barzek records that address and width next to
`fault_pc`. The second is what told a refused read from a stale pc, and the first
is what turned "address not located" into a width-dependent answer.
