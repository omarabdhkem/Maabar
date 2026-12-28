# Milestone 6: a call that returns

**Built and measured 28 December 2026, engine commit `c1521ef`, Rust 1.101.0, x86_64 Linux.**

Milestone 4 answered `exit` and refused everything else, because answering a call means continuing
the guest after it and the engine reports no address for the instruction that made it. This
milestone answers a call that returns: `write` to a descriptor, with the value it produced in
`X0`, and the guest running on from the instruction after the `svc`.

Three things make that work, and each is measured rather than assumed.

## The instruction after a call is a body

The engine enters a block only at an address the code map names, so the instruction after a
supervisor call has to be a body start before the run. The loader splits a body after every
exception instruction, and the segments keep the symbol's name with their offset into it:

```text
$ maabar guest/bin/write_hello.elf
entry _start at 0x210180, code map of 3 bodies: _start, _start+0x18, _start+0x24
```

`_start` is `mov x8, #64` up to `svc #0`; `_start+0x18` is the exit call; `_start+0x24` is the
`ret` after it. A body with no exception instruction is not split, which is why `exit_status`
still runs as one body.

## Which instruction ran is measured

The engine reports the kind and the immediate of an exception and no address, and an image's
supervisor calls are all `svc #0`, so the encoding alone does not say which one ran. The emulator
answers that by replaying the chain: every candidate in a copy of the code map is replaced by a
`brk` whose immediate is its index, and the chain is entered again from the address the run is at,
with the state the call left. The guest cannot tell the difference before the instruction that
stopped it, so the first exception the replay meets is that instruction, and its immediate names
the candidate.

Replaying from where the run is, rather than from the image's entry point, is what makes the
second call of a run locatable at all. The test `a_second_call_is_located_from_where_the_run_resumed`
fails when the replay starts at the entry: it finds the first call again and `cd` lands on
descriptor 1 instead of 2.

## The call table, and the descriptors it acts on

`syscall` names three of Linux's numbers. `exit` (93) and `exit_group` (94) end the run with the
low byte of `X0`. `write` (64) takes a descriptor, a buffer and a count from `X0..=X2` and returns
the count, or a negative errno: `EBADF` when the descriptor is not open for writing, `EFAULT` when
the buffer is not in the guest's address space. Any other number is refused by number rather than
guessed at:

```text
$ maabar guest/bin/syscall_unknown.elf
maabar: unimplemented supervisor call 63 at _start (0x210190)
```

The descriptors are a table: three slots open on the standard streams at entry, and a slot that is
not open is `EBADF`. The emulator collects what the guest writes instead of streaming it, because
a run is a value and what the guest wrote comes back with it:

```text
$ maabar guest/bin/write_hello.elf
entry _start at 0x210180, code map of 3 bodies: _start, _start+0x18, _start+0x24
runtime translated 2 target(s), fault SupervisorCall
exception: svc #0 in _start+0x18 at 0x2101a0
x0 = 0
syscalls answered: 2
stdout: "hello\n"
exit 0
```

Two translations, one per entry: the run entered the image once, and the instruction after the
write once.

The value the call produced is what the guest sees. `write_bad_fd` writes to descriptor 9 and then
exits with whatever `X0` holds, and the status is the low byte of `-EBADF`:

```text
$ maabar guest/bin/write_bad_fd.elf
x0 = 18446744073709551607
syscalls answered: 2
exit 247
```

## What this milestone does not claim

- **Nothing is streamed and nothing is a file.** A descriptor can only be one of the three standard
  streams, there is no `open`, no `read`, no seek and no close, and a guest's output arrives with
  the run rather than as it is written.
- **A buffer is read from one region or not at all.** The emulator has no page table, so a buffer
  that runs past the end of the region it starts in is `EFAULT` rather than stitched together from
  the next region.
- **The replay costs a second execution.** Every call whose word is not unique in the image pays
  for the guest's steps since the last call, because the emulator locates it by running the chain
  again. A real image has hundreds of `svc #0` sites, so this is the price of an exact answer
  without an address from the engine.
- **The run is bounded at `MAX_SYSCALLS`, 100 000 calls.** A guest that loops on a call that
  returns fails the run rather than hanging it.
- **A call is located only if the replay can take the same path.** Nothing outside the guest
  changes between the two runs, which is true today because only a supervisor call changes
  anything; it stops being true the first time a call reads a clock.
- **The real image is unchanged.** The static musl `hello` still stops at the engine's refusal of
  `X31` at `_start`, so nothing here has yet run under a real libc.

## The tests

`cargo test --workspace`, 51 tests: the 39 from milestones 1 to 5, and twelve new ones.

- `a_write_reaches_the_descriptor_the_guest_named`: `hello\n` on stdout, two calls, two
  translations, exit 0.
- `the_value_a_call_returns_is_what_the_guest_sees`: `-EBADF` in `X0`, status 247, nothing written.
- `a_second_call_is_located_from_where_the_run_resumed`: `ab` on one stream and `cd` on the other.
- `a_call_that_returns_is_not_the_call_the_run_stopped_on`: the reported exception is the exit, not
  the write it answered.
- `a_supervisor_call_the_table_does_not_hold_is_refused_by_number`: `read`, refused by number.
- Six unit tests over the table and the descriptors: the names, the count `write` returns, the two
  streams kept apart, `EBADF` for a descriptor the process does not have, `EFAULT` for a buffer
  outside the address space, and the low byte of `X0` as a status.
- `a_body_is_split_after_every_exception_instruction` and
  `a_body_with_no_exception_instruction_is_not_split`: the loader's rule, on an image built by
  hand in the test.
