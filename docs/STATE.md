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

Bytes at file offset `0x54ba4` are `00 00 01 ad`, family "loads and stores", class bits 31..21 =
`10101101000` - the largest refused class in the image, 272 words, first example `0xad018500` at
`0x00225150`. The mnemonic is not named here because no AArch64 disassembler is available in this
environment and a mnemonic written from memory is not evidence. Census at this head: 4263 bodies,
74230 words, 3485 refused (4.69%), 123 classes, against 5971 (8.04%) at `faee369`.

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

The emulator answers the calls in the table above and no others; there is no `open`, `read` or
`close`, no page table, no threads, and a call through a bare register is refused by design. The
argument block's `envp` is empty: the emulator does not pass the caller's environment and does not
pretend to. The engine reports the kind and the immediate of an exception but not its address, so the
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

The image's stop is a decode refusal and nothing else. At `4761edf` the 5.1 MB image still stops at
`0x264ba4` on `0xad010000`, the same word and the same address as at `1fc66ae`, in the loads and
stores family. The census at this head is 4263 bodies, 74230 words, 3485 refused (4.69%), 123
classes, unchanged from `1fc66ae`: the reachability fix moves which block starts are emitted, not
which words decode.

Bodies are finer than the image's symbol table - one per function, cut again after every call and
every exception - because the engine enters only an address the code map names as a body. A branch
into the middle of a body is therefore reported as a memory fault at the address the guest branched
to, which is the engine's rule and not something the loader can paper over.
