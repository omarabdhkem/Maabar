# Milestone 2: the guest address space

**Built and measured 28 December 2026, engine commit `b150ae1`, Rust 1.101.0, x86_64 Linux.**

Milestone 1 proved the seam. This milestone is the part of the machine the seam sits inside:
what memory a guest can reach, where it is, and what the emulator says when a guest reaches
outside it.

The claim is three sentences long.

- Every loadable segment of the image is mapped, including the bytes past the end of the file
  and the bytes two segments both describe.
- The stack is a region at a known address with a guard page below it that is not mapped, and
  a guest can store to it and read the value back.
- A store outside every region stops the run, and the emulator reports the guest address and
  the width of the access.

## The layout

`maabar <image> --layout` builds the address space and prints it without running anything. For
the `store_data` fixture:

```text
entry 0x2101d4
  image 0x00200000..0x002001d4 r--    468 byte(s), segment(s) 0
  image 0x002101d4..0x002101f0 r-x     28 byte(s), segment(s) 1
  image 0x002201f0..0x00220210 rw-     32 byte(s), segment(s) 2
  stack 0x7ffeffff0000..0x7fff00000000 rw-  65536 byte(s), sp 0x7fff00000000
  guard 0x7ffefffef000..0x7ffeffff0000 unmapped
```

One region per loadable segment, at the address the program header gives, with the size the
header gives: `p_memsz`, not `p_filesz`. The stack is the 64 KiB the engine allocates, with
`SP` at its top. The page below the stack is inside no region, which is what makes it a guard.

The permission column is descriptive, not enforced. The engine's guest memory is a byte region
with no page protection, so a store into the `r--` region succeeds where a kernel would fault.
What is enforced is presence: an address inside no region faults, and the emulator can name it.

## Zero fill, and the file's own bytes

Two fixtures separate the two ways a segment gets its contents.

`guest/store_data.rs` carries a writable `SLOT` whose first word is `15` in the file. The
guest reads that word, stores `40` over it, reads it back, and returns their sum:

```text
entry _start at 0x2101d4, unit of 2 bodies: _start, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
backend translator, 2828 bytes of x86_64, fault None
x0 = 55
```

`guest/store_bss.rs` declares 32 bytes in `.bss`, so the file supplies none of them. The guest
reads the word before writing it, which must be zero, stores `55`, reads it back, and returns
their sum:

```text
entry _start at 0x2101d4, unit of 2 bodies: _start, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
backend translator, 2828 bytes of x86_64, fault None
x0 = 55
```

55 is the assertion in both cases and it is 55 for different reasons: 15 came from the file
and 40 from the guest; 0 came from the zero fill and 55 from the guest. A loader that mapped
`p_filesz` bytes and stopped would fail the second one, and a loader that zeroed everything
would fail the first.

Both fixtures take the address of the data in `X0`, resolved by the loader from the image's
own symbol table, rather than reaching it with `adrp` and `add`. That is not a stylistic
choice: the ordinary sequence does not translate at the pinned engine commit, and
`docs/ENGINE-FINDINGS.md` records why.

## The stack and the guard

`guest/spill_stack.rs` moves `SP` down one 16-byte slot, stores `40` through it, loads it
back, restores `SP`, and returns the value plus 15:

```text
entry _start at 0x210180, unit of 1 bodies: _start
backend translator, 2246 bytes of x86_64, fault None
x0 = 55
```

`guest/fault_store.rs` is one store at whatever address the loader is told to use, so the
guard can be tested at its exact boundary. At the last word of the stack the store succeeds;
at the first byte of the guard page it faults, and the emulator names the address:

```text
$ maabar guest/bin/fault_store.elf --arg 140733193388024   # stack top - 8
backend translator, 1596 bytes of x86_64, fault None
x0 = 0

$ maabar guest/bin/fault_store.elf --arg 140733193318400   # guard base
backend translator, 1596 bytes of x86_64, fault GuestFault
guest fault at 0x7ffefffef000, 8 byte(s)
x0 = 140733193318400
```

The two addresses differ by one page and the runs differ by the fault, which is the test.

## How a fault gets an address

The engine's guest-fault code is a single number in the context, with no address and no width,
so the translated path alone cannot say where a guest faulted. The emulator locates it by
running the same unit a second time through the reference interpreter, on a fresh address
space, and taking the address and width from the interpreter's own error. When the interpreter
does not reproduce a memory fault, the emulator reports the fault with no address rather than
guessing one; `Run::guest_fault` is `None` in that case and the CLI prints
`guest fault, address not located`.

The second run starts from the image's initial memory, not from the memory the faulting run had
already written. For locating an address that is enough; it is not a snapshot of the faulting
run, and it does not claim to be.

## Nothing an image declares is dropped

Two segments that describe the same byte used to be a skip: the second one was left out of the
address space and the bytes it carried were lost. Now they are merged into one region, in
address order, with the later segment winning a byte both describe, which is the rule a loader
applying program headers in order also follows. `Layout::merged` counts the segments that had
to be merged, so the case is visible instead of silent.

The test `overlapping_segments_are_merged_and_the_later_bytes_win` builds such an image by hand:
segment 0 covers `0x1000..0x1010` with four file bytes and twelve of zero fill, segment 1
covers `0x1008..0x1010` with four bytes of `9`. The address space is one region of 16 bytes,
and `0x1008` reads `0x09090909`.

## What the loader refuses

`Image::parse` and `AddressSpace::from_image` now reject the images a kernel would also refuse,
each with an error that names the reason rather than the engine's byte count:

- an entry outside every executable segment (`ElfError::EntryNotExecutable`);
- a segment whose alignment is not a power of two, or whose address and file offset disagree
  modulo that alignment (`ElfError::MisalignedSegment`);
- a segment with more file bytes than memory bytes (`ElfError::BadSegmentSizes`);
- a segment larger than the engine's per-region limit, which the test
  `the_engine_region_limit_is_sixteen_mebibytes` measures at 16 MiB
  (`MaabarError::SegmentTooLarge`);
- a segment that reaches the stack or its guard page (`MaabarError::SegmentOverlapsStack`).

A body neither backend accepts is now reported with its symbol and the guest address of the
instruction, instead of as a bare engine error:

```text
$ maabar hello_aarch64
maabar: _start refused by the engine at 0x224964: unsupported ARM64 register X31 at code offset 20
```

## What this milestone does not claim

- No page permissions. Writes to an `r--` region succeed. Only presence is enforced.
- No heap. `brk` and `mmap` are syscalls, and there is no syscall boundary yet.
- No dynamic linking, no TLS initialisation, no relocation processing. The TLS segment of a
  real image is not mapped as a thread-local area.
- The whole image is still one translation unit. A real image has 38 places where one sized
  function ends before the next begins, and the engine's interpreter resolves `ADRP` against a
  position in one concatenated stream, which is only correct when the bodies are contiguous.
  The emulator does not work around that; it is recorded as finding 3 in
  `docs/ENGINE-FINDINGS.md`.
- A real image still does not run. The first thing that stops it is in the engine, not here,
  and it is not the address space: see findings 4 to 6.

## The tests

`cargo test --workspace`, 19 tests: the five from milestone 1, unchanged, and fourteen in
`crates/maabar-tests/tests/space.rs`.

- `every_loadable_segment_is_mapped_and_none_is_dropped`: one region per segment, at the
  header's address and size; the entry region is `r-x` and the data region is `rw-`.
- `the_stack_is_mapped_where_the_layout_says_and_the_page_below_it_is_not`: the stack is
  64 KiB, `SP` is its top, the guard is the page below it and neither it nor the byte below it
  is mapped.
- `a_data_segment_carries_the_bytes_the_file_supplies`: `SLOT` reads 15 before any run.
- `zero_filled_memory_starts_at_zero_and_covers_the_declared_size`: `.bss` supplies no file
  bytes, declares 32, and reads 0.
- `a_store_into_a_mapped_data_segment_is_read_back`, `a_store_into_zero_filled_memory_is_read_back`,
  `a_guest_can_spill_to_the_stack`: each fixture returns 55 through the translator, and the
  stack fixture puts `SP` back where it found it.
- `a_store_below_the_stack_names_its_address`: the fault is at the guard base, 8 bytes wide.
- `a_store_at_the_top_of_the_stack_does_not_fault`: the same fixture at the last stack word.
- `overlapping_segments_are_merged_and_the_later_bytes_win`.
- `an_entry_outside_an_executable_segment_is_refused`,
  `a_segment_whose_address_and_offset_disagree_is_refused`.
- `the_engine_region_limit_is_sixteen_mebibytes`, `a_segment_over_the_engine_limit_is_refused_by_the_loader`.
