# Milestone 9: the stack pointer the replay starts from

**Built and measured 28 December 2026, engine commit `c1521ef`, Rust 1.101.0, x86_64 Linux.**

Milestone 8 gave the guest an argument block at the top of its stack and pointed `SP` at `argc`.
That left one thing unsound: the engine's reference interpreter takes its initial `SP` from the
guest memory's own stack pointer, which is the end of the stack region, so a replay started 64
bytes away from where the run did. Any replay of `SP`-relative code was therefore answering a
different question from the one it was asked, and the fault localiser depends on replays.

## The fix, and what it costs

The argument block now lives in its own 64-byte region that starts exactly where the stack region
ends, so the address the interpreter starts from is the address the guest's `SP` holds:

```text
$ maabar guest/bin/read_sp.elf --layout
  stack 0x7ffeffff0000..0x7fff00000000 rw-  65536 byte(s), sp 0x7fff00000000
  args  0x7fff00000000..0x7fff00000040 rw-     64 byte(s), the entry stack pointer
  entry 0x7fff00000000..0x7fff00000040 argc 1, argv[0] "maabar" at 0x7fff00000030, envp empty, AT_NULL
```

The cost is that the layout is no longer exactly Linux's: on Linux the block sits *inside* the
stack, below its top, and `SP` points into the middle of the mapped stack. Here the block sits
above the region the stack grows down through, because the engine's memory fixes its own stack
pointer at the region's end and offers no way to set it. Putting the block at that address is what
makes one `SP` serve both the run and the replay. A setter on the guest memory, or an interpreter
that takes its initial `SP` from the caller, would let the block go back where Linux puts it.

## The test that keeps it true

`the_entry_stack_pointer_points_at_the_argument_block` now asserts the invariant directly:

```rust
assert_eq!(
    space.stack_pointer(),
    space.memory().stack_pointer(),
    "the reference interpreter starts where the run did, or a replay is unsound"
);
```

That assertion is false against the milestone-8 layout, where the two differ by the block's size,
so it is a test that fails on the thing it describes rather than a description of it.

## What this does not claim

- **The engine's interpreter is still not told the `SP`; it is arranged around.** The emulator
  chooses an address the engine already uses rather than telling the engine what the guest's `SP`
  is, and that arrangement is a property of this engine version.
- **The block is above the stack's growth area, not inside it.** A guest that computes
  `sp + size` and expects to find itself inside one contiguous stack region will not.
- **Nothing else about replays changed.** A replay is still bounded by the interpreter's subset of
  instructions, and the fault address the engine reports remains the better source when the two
  disagree.
