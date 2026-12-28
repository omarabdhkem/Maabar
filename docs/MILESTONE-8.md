# Milestone 8: the stack a process starts on

**Built and measured 28 December 2026, engine commit `c1521ef` on main, Rust 1.101.0, x86_64 Linux.
The last section was measured with two engine branches merged locally, and says so.**

The guest fault milestone 7 could not locate turned out to be the emulator's own stack layout. The
engine reported the address the guest touched: `0x7fff00000000`, which is exactly the stack
region's exclusive end, because the emulator handed the guest a stack pointer pointing one byte
past the last mapped byte of its own stack. A real `_start` loads `argc` from `[sp]` as its first
instruction, so no real image could start.

## The block

The stack now carries the argument block Linux gives a process, at the top of the stack, and the
guest's `SP` points at `argc` rather than at the end:

```text
$ maabar guest/bin/sum_bl.elf --layout
  stack 0x7ffeffff0000..0x7fff00000000 rw-  65536 byte(s), sp 0x7ffeffffffc0
  entry 0x7ffeffffffc0..0x7fff00000000 argc 1, argv[0] "maabar" at 0x7ffefffffff0, envp empty, AT_NULL
```

The shape is Linux's: `argc`, `argv` terminated by a null, `envp` terminated by a null, the
auxiliary vector terminated by `AT_NULL`, and the strings above them. `argv[0]` is the emulator's
own name and `envp` is empty, which is a plausible process entry and nothing more: it is not the
caller's environment and does not pretend to be. The layout report prints the block, so the next
person reading it can see what the entry `SP` points at without running anything.

## The fixture that should have existed all along

Every fixture up to this milestone wrote below `SP` with a pre-index store and never read `[sp]`,
which is exactly why a stack pointer pointing at an unmapped address went unnoticed.
`guest/read_sp.rs` loads `argc` from `[sp]` and `argv[0]` from `[sp, #8]`, the first two things a
real `_start` does, and `the_entry_stack_pointer_points_at_the_argument_block` asserts the values
and that the block's end is the stack top.

## What this does not claim

- **`envp` is empty and the auxiliary vector holds only `AT_NULL`.** A program that reads
  `getauxval` or walks `envp` finds nothing, which is honest for an emulator that has no
  environment of its own to pass on.
- **The reference interpreter still starts at the stack's end, not at the block.** The engine's
  interpreter takes `SP` from the memory it is given, and the memory's stack pointer is the end of
  the region. So a replay for fault localisation starts from a different `SP` than the run did,
  and can fault somewhere else. The engine's own fault address is what makes that acceptable.
- **On main the real image still stops before any of this.** Main pins `c1521ef`, which refuses
  `X31` at `_start`; the block is measured with the engine branches that fix that and report the
  fault address, merged locally and pinned by path.

## What the block bought

With the block in place and the two engine changes merged, the 5.1 MB static musl image gets past
`_start`, past the stack read, and into `__libc_start_main`:

```text
$ maabar hello_aarch64
maabar: __libc_start_main refused by the engine at 0x25e440: unsupported ARM64 instruction 0x8b21cc42 at code offset 24
```

That is the first time this emulator has run a real image into libc. The wall is now a decode gap
in the engine rather than a layout mistake here: `0x8b21cc42` at `0x25e440` is `ADD` (extended
register), the `sxtw`-indexed form, which the decoder does not have. Finding 12 has the bytes and
the field decode.
