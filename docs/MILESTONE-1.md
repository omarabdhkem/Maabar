# Milestone 1: the seam, both halves

**Built and measured 26 December 2026, engine commit `b150ae1`, Rust 1.101.0, x86_64 Linux.**

Every number below belongs to `b150ae1`. At the commit milestone 4 pins, `c1521ef`, an indirect
call is refused at translation instead of falling through to the interpreter, so the second half
of this milestone reads differently there; `docs/MILESTONE-4.md` says what changed and why.

The milestone is not "it runs a program". It is that the two projects meet correctly, in both
of the directions that matter: the engine carries a real call from one guest function to
another, and when the engine refuses a function the emulator catches it, names it, and still
gets the right answer.

## The fixtures

Two freestanding AArch64 ELFs, `guest/sum_bl.rs` and `guest/sum_blr.rs`, built by
`scripts/build-guest.sh` with `rustc --target aarch64-unknown-none`, `-C panic=abort` and
`-C link-arg=-nostdlib`. No standard library, no C runtime, no linker script: the image
contains two functions and nothing else.

Both compute 1 + 2 + ... + 10 = 55 by looping in a callee named `accumulate`. They differ in
one thing only, the call:

- `sum_bl` calls with `bl accumulate`, a static branch the translator resolves.
- `sum_blr` calls with `blr x2`, where the emulator resolved `accumulate` from the image's
  symbol table and put its address in X2. A register target is not a static branch, so this
  is the word the translator refuses.

Both `_start` functions preserve `X30` across the call in `X9`, as AArch64 code that calls
must, because `bl` and `blr` both overwrite the link register.

## Half one: translated, and equal to the host

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
backend translator, 1304 bytes of x86_64, fault None
x0 = 55
```

The unit is two bodies entered at `_start`; the engine lowers the pair into one 1,304-byte
x86_64 image; the emulator seals it and calls it through its own 40-line System V stub. The
block returns with fault 0, so it left through its return and not through the step budget or
a guest memory fault.

The comparison is against the same computation on the host: `(1..=10).sum::<u64>()`. The test
asserts `run.x0 == host_sum(10)`, and separately that the number is 55, so a host-side
mistake cannot make a guest-side mistake agree with it.

## Half two: refused, named, and still correct

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
refused: _start refused word 0xd63f0040 at +16 (guest 0x210190)
backend interpreter
x0 = 55
```

`0xd63f0040` is `blr x2`, the fifth instruction of `_start`, at guest address `0x210190`. The
report names the symbol, the word and the offset, which is what a person needs to find the
function and the instruction. The run then goes to `InterpreterBackend`, which executes the
same unit and returns the same 55.

The value being equal across the two paths is the point: the refusal did not become a wrong
answer, and it did not become a silent fallback either. The emulator knows it fell back, and
so does the caller (`Run::fell_back`).

## What the tests assert

`cargo test --workspace`, five tests:

- `loader_reads_the_freestanding_image`: two bodies, `_start` at the image entry, seven
  instructions and five instructions, so the loader's symbol and size handling is checked
  against the assembler's own `.size` directives.
- `translated_path_matches_the_host`: the translated path returns 55 with fault `None`.
- `the_two_engine_paths_agree_on_the_same_unit`: the same unit through both engine backends
  gives the same 55, which is the engine's own two-path property seen from the emulator.
- `refused_function_is_named_and_interpreted`: the refusal names `_start`, the word
  `0xd63f0040`, the offset 16 and the guest address, and the run still returns 55.
- `a_file_that_is_not_an_image_is_refused`: the loader rejects a non-ELF.

## What this milestone does not claim

It does not claim a program runs. There are no syscalls, no threads, no signals, no dynamic
linking and no address space beyond the segments the image declares. Those are the next
milestones, and the engine's dispatch work (R-1) and syscall exit (R-2) are what they wait on.
