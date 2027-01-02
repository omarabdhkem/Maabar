# Maabar

**An AArch64 user-mode emulator, built on the [Barzek](https://github.com/omarabdhkem/Barzek) translation engine.**

*Named after معبر, the crossing: the place where one machine's code passes into another's.*

Maabar hands an AArch64 program to a machine that is not AArch64 and runs it. No ROM, no
system image, no vendor UI: you give it an AArch64 ELF and it loads it, builds an address
space, and executes it through Barzek, which translates the code to x86_64.

Maabar and Barzek are separate projects, and this is deliberate. Barzek is a translation
engine: a decoder, a lowerer, a code cache, W^X executable memory and a reference
interpreter. It has no idea what a program is. Maabar is the machine around it.

| Maabar owns | Barzek owns |
| --- | --- |
| the guest ELF loader and address space | decode |
| the execution loop | lowering to x86_64 |
| guest state at every boundary | the code cache |
| syscall semantics | executable memory |
| the device and file model | the interpreter fallback |
| threading | the refusal vocabulary |

Nothing in Maabar calls `proxy-bridge`, Barzek's Android `NativeBridgeItf` integration. That
integration is one consumer of the engine; this is another, and it shares no code with it.

Maabar publishes no ABI. It is a Rust library and a Rust binary, with no `cdylib`, no C
headers and no exported C symbols, because the engine's block entry convention is still
moving and nothing here should freeze it.

## Status

Milestone 1: the seam, proved in both directions.

- A freestanding AArch64 ELF, built with `-nostdlib`, whose entry calls a second function,
  is loaded by Maabar's own loader, translated by Barzek, and returns the value the host
  computes for the same arithmetic.
- A function Barzek refuses is caught, reported with its symbol, its offending word and its
  offset, handed to the interpreter backend, and still returns the correct value.

Milestone 2: the guest address space.

- Every loadable segment is mapped, including the bytes past the end of the file and the bytes
  two segments both describe; the stack is a region with `SP` at its top and an unmapped guard
  page below it.
- A guest stores into a data segment, into zero-filled memory and through `SP`, and reads each
  value back; a store into the guard page stops the run with the guest address and the width
  of the access.
- The loader refuses an entry outside code, a misaligned segment, a segment larger than one
  engine region, and a segment that reaches the stack.

Milestone 3: thread-local storage.

- The image's `PT_TLS` template is copied into a block for the initial thread, zero-filled to
  the declared size, and placed so that a 16-byte-aligned thread pointer sits at its end, which
  is where the ABI addresses the block from.
- `--arg-tls` hands a guest that pointer, and the fixture reads its thread-local words through
  it. A guest cannot read `TPIDR_EL0` yet: the engine lowers every system register to a
  constant, so the pointer has to be handed over in a register.

Milestone 4: the syscall boundary.

- The engine surfaces `SVC`, `BRK` and `HLT` with their own fault codes and immediates and leaves
  the guest register file as it stood; the emulator decides what a call means.
- `exit` and `exit_group` end a run with the guest's status, which the CLI returns as its own.
- Every other supervisor call is refused by number, because answering one means resuming the
  guest after it and the engine does not report where the instruction was.

Milestone 5: the engine's runtime.

- A run is a code map of the image's bodies and one entry address. The engine translates a call
  target when the chain reaches it, so a body nothing reaches is never translated.
- A call through a slot the loader bound resolves, which is the shape a PLT stub has;
  `--slot SLOT=SYMBOL` is how the loader binds one.
- The loader settles what a real symbol table asks for: one body per address, and a declared size
  that stops where the next symbol starts. Without that the static musl image never reached the
  engine.

Milestone 6: a call that returns.

- `write` to a descriptor is answered, with the value it produced in `X0`, and the guest runs on
  from the instruction after the `svc`. `exit` and `exit_group` end the run.
- The descriptors are a table: three slots open on the standard streams at entry, and a slot that
  is not open is `EBADF`. What the guest writes comes back with the run.
- A call is located by its encoding when the image has one such word, and otherwise by replaying
  the chain with every candidate replaced by a `brk` that carries its index.

Milestone 8: the stack a process starts on.

- The guest's entry `SP` points at an argument block: `argc`, `argv`, `envp`, `AT_NULL`, with the
  strings above them, so `[sp]` is readable the way a real `_start` expects. The block sits at the
  address the engine's reference interpreter starts from, so a replay begins where the run did.
  `--layout` prints the block.
- With the engine's `X31` and fault-address branches, the static musl image now runs through
  `_start` and stops inside `__libc_start_main` on a decode gap in the engine, not on a layout
  mistake here.

A program that needs a call the table does not hold still does not run, and a call through a bare
register is still refused: the engine resolves an indirect call only from a slot it can see.
`docs/ENGINE-FINDINGS.md` records what stops a real image, with the words and addresses
measured.

## Checks

```sh
cargo test --workspace          # the suite
cargo fmt --all --check         # formatting
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-census.sh          # the tests are the ones the census lists
scripts/check-doc-counts.py     # the counts this page states are the tree's
```

The census check exists because a change deleted five tests and the suite stayed green: a block
replacement whose range covered more than it was meant to. The census is a list of test names, and
the check fails when the tree and the list disagree, so removing a test is a visible two-line change
rather than a suite that is quietly smaller. `scripts/test-census.sh --update` rewrites it. It holds
249 test names, and the count below is checked rather than trusted.

The last one is the same idea for this page. It holds 60 guest fixtures, and the number of fixtures
and the number of tests above are compared with `scripts/build-guest.sh` and the census by
`scripts/check-doc-counts.py`, which fails when a count here disagrees with the tree, and also when
the sentence stating it is gone. So adding a test or a fixture is a change to this page in the same
commit, and the number here cannot drift away from the thing it describes. Only this page is read:
the numbers in `docs/STATE.md` and the milestone documents are pinned to a commit, and comparing
them with today's tree would fail forever.

All of them pass at this commit. The guest fixtures are built by the suite itself, so `rustc` needs
the `aarch64-unknown-none` target and `rust-lld`, which the standard rustup toolchain has.

Every test binary builds all the guest fixtures the first time it needs one, so running two of them
at once writes the same output files twice and one of them fails with `guest fixture build failed`.
That reads like a regression and is not: run the test binaries one at a time. A single binary also
spends most of a minute in that build, so a wall-clock limit shorter than that will kill a suite
before its tests start, which reads as no result rather than as a failure.

The order that works when the whole workspace has to be built on a slow or single-core machine, and
the order the three checks have to be run in for the same reason:

```sh
cargo test --workspace --no-run -j 8   # build once, up front
scripts/test-census.sh                 # then the census, which only lists
cargo clippy --workspace --all-targets -- -D warnings
```

The census runs `cargo test --workspace -- --list`, so run against a cold tree it spends its whole
budget compiling and reports nothing. Building first is not an optimisation here; it is what makes
the census finish.

An integration test builds every guest fixture the first time it needs one, so a single test binary
spends about a hundred seconds before it does anything. When a shell call is capped shorter than that,
build the binary and run it directly, which keeps the fixture build inside the call that runs the test:

```sh
cargo test -p maabar-tests --test files --no-run
target/debug/build/maabar-tests/*/out/files-* a_guest_connects_to_a_host_listener
```

Two things about that command that cost an evening between them. The binary needs the same environment
a `cargo test` run has, `PATH` included: without `rustc` on it the fixture build fails in a hundredth of
a second with `guest fixture build failed`, which reads like a broken build and is a missing path. And
`ls -t target/debug/build/maabar-tests/*/out/files-*` matches the object files beside the binary as
well, so filter names containing a dot or the shell will try to execute a `.rcgu.o`.

`docs/MILESTONE-1.md` to `docs/MILESTONE-18.md` have the milestones with their numbers
(there is no 7 and no 10),
`docs/SEAM.md` has the split, and `docs/ENGINE-FINDINGS.md` records what building against the
engine turned up.
`docs/CHAIN-MODEL.md` says what a chain is, who owns its root, and what a return from one
means, written before the dispatcher that ends one was changed.

## The engine commit this is built against

Barzek at `967b8f3`. The pin tracks `main` directly now; the earlier `c1521ef` sat there only
because the arm64 lowering slice was still under review. The milestone 4 work is written to
rebase, and each document says which commit its numbers were measured at. Milestones 1 to 3 were
measured at `b150ae1`.

## Quick start

You need an x86_64 Linux host and Rust 1.90 or newer.

```sh
git clone https://github.com/omarabdhkem/Maabar
cd Maabar
cargo build --workspace
./scripts/build-guest.sh          # the 60 AArch64 test images
./target/debug/maabar guest/bin/sum_bl.elf
./target/debug/maabar guest/bin/store_data.elf --layout   # the address space
./target/debug/maabar guest/bin/exit_status.elf           # a supervisor call
./target/debug/maabar guest/bin/plt_call.elf --slot slot=accumulate   # a call through a slot
./target/debug/maabar guest/bin/write_hello.elf          # a call that returns, then an exit
```

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
backend translator, 1304 bytes of x86_64, fault None
x0 = 55
```

The second fixture is the refusal:

```sh
./target/debug/maabar guest/bin/sum_blr.elf --arg 0 --arg 0 --arg-symbol accumulate
```

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
refused: _start refused word 0xd63f0040 at +16 (guest 0x210190)
backend interpreter
x0 = 55
```

`--arg-symbol accumulate` is the loader doing its job: the name is resolved against the
image's own symbol table and the address arrives in X2, so the guest can call through a
register. The translator cannot lower `blr`, because a register target is not a static
branch, so the run falls to the interpreter and still returns 55.

Four more fixtures exercise memory: `store_data` stores into a data segment and reads it back,
`store_bss` does the same in zero-filled memory, `spill_stack` stores through `SP`, and
`fault_store` stores at whatever address it is given, which is how the guard page below the
stack is tested at its exact boundary:

```sh
./target/debug/maabar guest/bin/fault_store.elf --arg 140733193318400
```

```text
entry _start at 0x210180, unit of 1 bodies: _start
backend translator, 1596 bytes of x86_64, fault GuestFault
guest fault at 0x7ffefffef000, 8 byte(s)
x0 = 140733193318400
```

## Licence

Apache-2.0.
