# Milestone 3: thread-local storage

**Built and measured 28 December 2026, engine commit `b150ae1`, Rust 1.101.0, x86_64 Linux.**

An AArch64 program's thread-local variables do not live where the image puts them. The image
carries a template; each thread gets a copy, and code finds its copy through the thread pointer
at negative offsets from it. That copy is the loader's job, and this milestone does it for the
initial thread.

The claim is two sentences.

- The loader reads the image's `PT_TLS` template, copies the bytes the file supplies into a
  block of the declared size, zero-fills the rest, and places a thread pointer at the block's
  end, 16-byte aligned, with the block starting at the alignment the image asked for.
- A guest handed that pointer reads its thread-local words back out of the block.

And one boundary, stated up front: at the pinned engine commit a guest cannot ask for the
pointer, because `MRS Xt, TPIDR_EL0` is lowered to a constant zero. The block exists and is
correct; the guest is given its address in a register, the way this emulator already hands a
guest any address the image cannot compute.

## The template

`Image::tls` is the parsed `PT_TLS` header: the address the template is linked at, the bytes the
file supplies, the size the block needs, and the alignment it needs. For `guest/tls_read.rs`:

```text
file_size 8, memory_size 16, align 8
```

which is one word of `.tdata` holding `21` and one word of `.tbss` that the file does not supply.

## The block

The block is placed just below the stack's guard page, and its end is the thread pointer. Both
ends of that arithmetic are fixed by the ABI: the block starts at an address aligned to the
image's `p_align`, and the pointer must be 16-byte aligned, so the pointer is the block's end,
not its start.

That means the base sometimes has to step down from the page-aligned address it would otherwise
take. `guest/thread_pointer.rs` is the small case that shows it: an 8-byte block at 8-byte
alignment, where a page-aligned base would put the pointer at `...0008`.

```text
$ maabar guest/bin/thread_pointer.elf --layout
entry 0x210244
  image 0x00200000..0x00200244 r--    580 byte(s), segment(s) 0
  image 0x00210244..0x00210250 r-x     12 byte(s), segment(s) 1
  image 0x00220250..0x00221000 rw-   3504 byte(s), segment(s) 2
  tls   0x7ffefffeeff8..0x7ffefffef000 rw-      8 byte(s), thread pointer 0x7ffefffef000
  stack 0x7ffeffff0000..0x7fff00000000 rw-  65536 byte(s), sp 0x7fff00000000
  guard 0x7ffefffef000..0x7ffeffff0000 unmapped
```

The base is `0x7ffefffeeff8`, which is 8-byte aligned and 8 bytes below the pointer, and the
pointer `0x7ffefffef000` is 16-byte aligned. The larger fixture, with a 16-byte block, needs no
step:

```text
  tls   0x7ffefffeeff0..0x7ffefffef000 rw-     16 byte(s), thread pointer 0x7ffefffef000
```

## The guest reads it

`--arg-tls` fills the next argument register with the initial thread's pointer, which is what
`--arg-symbol` does for a symbol's address. The fixture then addresses the block the way the ABI
does, at negative offsets from the pointer:

```text
$ maabar guest/bin/tls_read.elf --arg-tls
entry _start at 0x210244, unit of 2 bodies: _start, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
backend translator, 2256 bytes of x86_64, fault None
x0 = 55
```

55 is `21` from the file's word, `0` from the zero-filled tail, and `34` the guest adds. A
loader that mapped the template without copying it, or copied it without zero-filling the tail,
returns something else.

## A real image's template

The static `aarch64-unknown-linux-musl` hello world from milestone 2 carries `PT_TLS` of 0x30
file bytes and 0x50 in memory, alignment 8. The layout places its block and pointer:

```text
  tls   0x7ffefffeefb0..0x7ffefffef000 rw-     80 byte(s), thread pointer 0x7ffefffef000
```

Nothing reads it yet, for the reason below.

## The boundary: a guest cannot ask for the pointer

`MRS Xt, TPIDR_EL0` is in the engine's subset and it runs, but
`SystemRegister::value()` is a compile-time constant and the thread pointers read as zero. A
translated block therefore returns 0 no matter what the loader built, and there is no system
register in `GuestContext` for the emulator to put a value into.

```text
$ maabar guest/bin/thread_pointer.elf
entry _start at 0x210244, unit of 2 bodies: _start, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
backend translator, 999 bytes of x86_64, fault None
x0 = 0
```

That image declares thread-local storage, so the loader did build a block and does have a
pointer for it (`0x7ffefffef000` above); the guest still reads 0. The test
`the_guest_reads_tpidr_el0_as_zero_while_the_loader_has_a_pointer` asserts exactly that, on
purpose: it is a sentinel that fails the day the engine carries a real thread pointer, which is
when this milestone's last step can be finished. `docs/ENGINE-FINDINGS.md` records the request.

## What this milestone does not claim

- One thread, so one block. There is no thread creation and no per-thread storage beyond this.
- No thread control block. The pointer is the block's end; a TCB at and above it is what a
  thread library would put there, and there is no thread library yet.
- No `__tls_get_addr` and no dynamic TLS. A dynamically loaded object's TLS needs a runtime
  linker, and there is none.
- No `PT_GNU_RELRO` handling. The read-only-after-relocation region is not made read-only,
  because the engine's guest memory has no protection at all.
- The template's address is not required to fall inside a loadable segment. Real images put it
  there, and this loader does not check.

## The tests

`cargo test --workspace`, 26 tests: the 19 from milestones 1 and 2, and seven in
`crates/maabar-tests/tests/thread_local.rs`.

- `the_thread_local_block_carries_the_images_bytes`: sizes and alignment from the header, base
  aligned to it, pointer 16-byte aligned and equal to the block's end, block below the guard
  page, region writable, `21` at the block's first word and `0` at its second.
- `a_guest_addresses_the_block_from_the_thread_pointer`: the fixture returns 55.
- `an_image_without_thread_local_storage_has_no_block`: no `PT_TLS`, no block, no region.
- `the_block_is_placed_at_the_alignment_the_image_asks_for`: a synthetic image with an 8-byte
  block at 8-byte alignment, where the base has to step down for the pointer to be 16-byte
  aligned, and the block still holds the file's bytes in order.
- `a_thread_local_header_with_impossible_sizes_is_refused`: more file bytes than memory bytes.
- `the_guest_reads_tpidr_el0_as_zero_while_the_loader_has_a_pointer`: the sentinel above.
- `a_writable_thread_local_block_is_not_shared_with_the_image`: writing the block leaves the
  image's template alone.
