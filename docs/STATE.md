# State, 28 December 2026, 07:00 EET

Where this repository is, what is waiting, and what the next person should do first. Written at the
end of an overnight run; every number here was measured on the head named beside it.

## main

`43ce437`. Milestones 1 to 9 are merged, linearly: the seam and the unit, the address space and
fault localisation, the thread-local block and thread pointer, the syscall boundary, the engine's
runtime, a call that returns, the guest-fault localisation, the entry stack block, and the replay's
stack pointer.

`cargo test --workspace` is 52 tests, `cargo fmt --all --check` is clean, and
`cargo clippy --workspace --all-targets -- -D warnings` is clean. The three commands are in the
README.

## Branches

- `engine-main-faee369` (pushed, unmerged): the pin at the engine's own main, the census binary, the
  probe script, and the refusal fixture moved off `ADR` because `ADR` decodes now. 52 tests, fmt and
  clippy clean. It is not merged because the image still does not print, and the pin is the one
  thing that should only move when the run gets somewhere.
- `milestone-7-fault-address` (pushed, unmerged): narrows a fault replay to the bodies the runtime
  entered and grows it by the branch targets the reference interpreter needs. Two tests fail
  without it. It is unmerged because the engine now reports the fault address itself, which is the
  better source, and the decision on whether to keep the replay at all is open.
- `renovate/configure` is the repository's own automation.

## The syscall table, as of this branch

`write`, `writev`, `exit`, `exit_group`, `brk`, `mmap` (anonymous only), `getrandom`,
`set_tid_address`, `ioctl`, `prctl`, `mprotect`, `sigaltstack`, `rt_sigaction`. The heap grows up
from the first page after the image; an anonymous mapping grows down from the page below the thread
block. Everything else refuses by number.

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

**What the anomaly was, for the record.** A fixture that makes six calls in a row and exits with the sum of
their answers works. A fixture that calls `mmap` and then stores and loads through the mapping
(`/tmp/cand/mmapmin.elf`, 13 instructions, two `svc #0`) does not: the run reports the *second* call
as `mmap` again with `X8` still holding 222, as if the instructions between the two `svc`s were
skipped, and then faults. A shorter version with only three instructions after the `mmap` works and
returns the mapped address. So the shape is "a resumed body with several instructions after the call",
and it is not yet established whether the engine is skipping them or the emulator is resuming
somewhere it should not. That is the first thing the next run should settle.

## What is next, in order

1. **The syscall handlers, with a fixture each** - see item 3 below, which is now unblocked.
2. **The structures those calls fill are already written down** in `crates/maabar-core/src/layout.rs`:
   `struct stat` (128 bytes, the kernel's `asm-generic` offsets, with the URL of the header it was
   taken from), `struct utsname` (6 x 65), `struct timespec` and `struct iovec`. Each is a list of
   fields with explicit offsets, and the tests assert the size, every offset a consumer reads, and
   that the fields tile the structure with no gap. They were written before the handlers on purpose:
   a wrong layout reads as data and misleads every consumer, and it needs no run to get right.
3. **`openat`, `read`, `close`, `lseek`, `fcntl`, `uname`, `fstat` handlers.** None of them is in the table
   yet, and each needs the same two things the calls in milestone 10 got: an answer that is true, and
   a guest fixture that proves the guest continued with it in `X0`. A descriptor that holds a real
   file is the cheap part — `FileDescriptors` has a slot a `std::fs::File` can sit in — and `fstat`
   is the one to be careful with: a `struct stat` filled in wrongly is a lie that reads as data.
4. **Then the pin.** `engine-main-faee369` moves the pin; it is unmerged until the image gets
   somewhere, so that main never claims more than it does.

## Waiting on the engine

The integer load/store batch (unscaled, register-offset, pre/post-index) — see the wall below. The
`ADR` and extended-register `ADD` gaps are closed, and the entry-SP setter exists, so the block can
go back inside the stack when someone spends the hour on it: the change is to place the block at
`stack_top - ENTRY_BLOCK_SIZE` again, set the memory's stack pointer to the block, and keep the
invariant test (`space.stack_pointer() == space.memory().stack_pointer()`) as it is.

## The wall, with the bytes

`main` pins the engine's own main, `faee369`, which carries `X31`, the extended-register `ADD`, the
fault address and the entry-SP setter. The 5.1 MB static musl image runs through `_start`, through
`__libc_start_main`, and stops inside `__init_libc`:

```text
maabar: __init_libc refused by the engine at 0x25e2c0: unsupported ARM64 instruction 0x385ff001 at code offset 236
```

The bytes at `0x25e2c0`, read from the image at file offset `0x4e2c0`:

```text
01 f0 5f 38        -> word 0x385ff001
```

Fields: size (bits 31-30) = 0, bits 29-27 = `111`, V = 0, bits 25-24 = `00`, bits 11-10 = `00`,
imm9 = -1, Rn = x0, Rt = x1: the load/store unscaled immediate group at byte size, which is what a
byte-at-a-time string scan emits.

## The census, and the command that keeps it current

`scripts/probe-real-image.sh [image]` prints the census and then where the run stops, so one
command answers "how far does it get now" after every engine change. On `faee369`:

```text
1008 bodies, 74226 words, 5971 refused (8.04%), 3475 distinct word(s), 147 class(es)
  3067  loads and stores
  1133  data processing (immediate)
   968  data processing (SIMD and FP)
   648  data processing (register)
    72  branch, exception or system
    72  data processing (register), register X31
    11  unallocated or reserved
```

A word in a body can be a literal pool rather than an instruction, so the census is a list of
candidate walls, not a proof of them: the run is what decides.

## How far the real image gets

It is the first time any of this has run a real image into libc: `_start` completes, the argument
block is read, `__libc_start_main` is entered, and the run stops nine instructions later than it
did before the extended-register fix. No libc code has been executed to completion and nothing has
printed anything yet.

## Not claimed

The emulator answers `write`, `exit` and `exit_group` and no other call; there is no `open`, `read`
or `close`, no page table, no threads, and a call through a bare register is refused by design. The
argument block's `envp` is empty and its auxiliary vector holds only `AT_NULL`. The extended-register
`ADD` and the fault address are engine branches, not released engine commits, which is why the pin
on `main` is still `c1521ef`.
