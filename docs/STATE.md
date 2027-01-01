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

- `milestone-7-fault-address` (pushed, unmerged): narrows a fault replay to the bodies the runtime
  entered and grows it by the branch targets the reference interpreter needs. Two tests fail
  without it. It is unmerged because the engine now reports the fault address itself, which is the
  better source, and the decision on whether to keep the replay at all is open.
- `renovate/configure` is the repository's own automation.

## Waiting on the engine

1. **The entry stack pointer.** The engine's guest memory fixes its own stack pointer at the end of
   the stack region and offers no setter, so milestone 9 put the argument block *above* the stack,
   at that address, rather than inside the stack where Linux puts it. A setter would let the block
   move inside; the invariant test (`space.stack_pointer() == space.memory().stack_pointer()`) is
   what proves the two still agree afterwards.
2. **`ADR`.** See the wall below.

## The wall, with the bytes

Pinning the engine at `f3139b0` (which carries `X31`, the fault address, and the extended-register
`ADD`) and adding the two new `GuestContext` fields to the two literals in `exec.rs`, the 5.1 MB
static musl image runs through `_start` and into `__libc_start_main`, and stops here:

```text
maabar: __libc_start_main refused by the engine at 0x25e464: unsupported ARM64 instruction 0x10fffc43 at code offset 60
```

The bytes at `0x25e464`, read from the image at file offset `0x4e464`:

```text
43 fc ff 10        -> word 0x10fffc43
```

Fields: bit 31 = 0, bits 28-24 = `10000`, `immlo` = 0, `immhi` = `0x7ffe2`, `Rd` = x3. That is
`ADR` with a negative immediate of 120, so its target is `0x25e3ec`; the bytes there are
`fd 7b bd a9`, `stp x29, x30, [sp, #-48]!`, a function entry. `ADR` is finding 5, measured at
milestone 2: the engine does not decode it, and `lld` emits it wherever a local label is in range.

## How far the real image gets

It is the first time any of this has run a real image into libc: `_start` completes, the argument
block is read, `__libc_start_main` is entered, and the run stops nine instructions later than it
did before the extended-register fix. No libc code has been executed to completion and nothing has
printed anything yet.

## Not claimed

The emulator answers `write`, `exit` and `exit_group` and no other call; there is no `open`, `read`
or `close`, no page table, no threads, and a call through a bare register is refused by design. The
argument block's `envp` is empty and its auxiliary vector holds only `AT_NULL`. The extended-register
`ADD` and the fault address are engine branches, not released engine commits. The pin on `main` is
`967b8f3`. It sat at `c1521ef` while the arm64 lowering slice was under review; that slice merged,
the full `translation-core` suite passes in release, so the pin moved.
