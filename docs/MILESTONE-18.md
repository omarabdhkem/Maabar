# Milestone 18: an image the loader can find its way into

The engine runs what we build. It does not run what Debian builds: `busybox-static` for arm64, pinned
in `scripts/real-images.lock` and fetched by `scripts/fetch-real-image.sh`, is refused before a single
syscall - `the guest image has no function bodies in an executable segment`.

That refusal is one wall, and when this plan was first written it named three causes behind it. Two of
the three turned out to be already built, which is worth recording rather than quietly deleting:

- **Bodies without symbols: missing, and the wall.** The loader builds its bodies from the static
  symbol table, and this image has none.
- **Fixed addresses: already there.** `AddressSpace::from_image` maps each run at the `vaddr` the image
  names (`space.rs`, `from_image_with_arguments`), so an `ET_EXEC` image is already placed where its
  headers say. What was missing was the proof, and the proof is a test that asserts it, not a code
  path.
- **TLS: already there.** `place_thread_local` (`space.rs:600`) places the `PT_TLS` block with its
  alignment, `exec.rs:590` reads `space.layout().tls` into the initial thread pointer, and
  `exec.rs:671` puts it in the context before the first guest instruction. `tests/thread_local.rs`
  has four tests over the `tls_read` fixture, one of which asserts a guest addresses the block through
  the thread pointer.

So this milestone is smaller than its first draft: one missing piece, plus two proofs that what is
already built is what busybox needs. A plan that claims work which exists is a defect of the same
kind as a document that says a false thing about the engine.

## What the target actually is, measured from the file

Read out of `/tmp/busybox-arm64` (1,846,504 bytes, the program inside the pinned `.deb`):

```
e_type 2 (ET_EXEC)  e_machine 183  entry 0x400580
  PT_LOAD       flags=5  vaddr=0x400000  filesz=1777866  memsz=1777866  align=65536
  PT_LOAD       flags=6  vaddr=0x5c9850  filesz=36040    memsz=64952    align=65536
  PT_NOTE       flags=4  vaddr=0x400190  filesz=68
  PT_TLS        flags=4  vaddr=0x5c9850  filesz=40       memsz=152      align=16
  PT_GNU_STACK  flags=6
  PT_GNU_RELRO  flags=4  vaddr=0x5c9850  filesz=26544
```

No `PT_INTERP` (it is static), no `PT_DYNAMIC` (nothing to relocate at run time). Sections: no
`.symtab`, no `.dynsym`; the executable ones are `.init`, `.plt`, `.text`, `__libc_freeres_fn`, `.fini`.

Three facts, three consequences: `ET_EXEC` means the addresses are the image's, not ours; `PT_TLS`
means TLS is not optional for this binary; no symbol table means bodies have to come from somewhere
else.

## Read this first: bodies come from the seam, not from a second parser

The obvious move - parse `.eh_frame` inside `maabar-core` - is the wrong one, and it is worth writing
down why before anyone does it. The engine's code map already knows how to take body starts from an
image's unwind tables; a loader that grows its own FDE parser is two parsers in two repositories that
will drift, and drift between two discoveries of the same thing is the defect that produced this wall
in the first place: the loader was written to one source of truth, the symbol table, and nobody noticed
the second source existed.

So the body-discovery strategy is the seam: `maabar-core` hands the engine what the image has - symbols
when it has them, the unwind tables always - and the engine answers with the bodies. What `maabar-core`
owns is the refusal: a body the engine cannot find is refused by name, with its address, exactly as
`call or branch to a target with no body` already does. A missing body is loud and cheap; an invented
one is silent and the engine executes garbage with full confidence. That asymmetry is the rule the
whole milestone is built on.

**The engine rev this needs is not published yet.** The emulator pins `translation-core` at Barzek
`ab148b01a2e5c9eea9a0663f72141a9453115edd`, and that remote advertises exactly one ref, that commit.
The pinned tree has no `.eh_frame` handling at all. Until a rev is published that takes FDE starts,
step 4 cannot start, and steps 1 to 3 are written to land without it.

## The two questions this plan settles

**Where does the image go?** Where its headers say. An `ET_EXEC` image names its own addresses, and
the loader places each `PT_LOAD` at its `vaddr` with its own alignment, refuses two segments that
overlap, refuses a segment that would cover the engine's own structures, and starts the heap above the
highest one. A `PIE`/`ET_DYN` image keeps today's behaviour - placed at a base the loader chooses - so
both kinds are one path with the base as the only difference.

**What does the thread pointer point at, and when?** `PT_TLS` gives a template (`filesz` bytes of
initialised data) and a block size (`memsz`), with an alignment. The engine's initial thread pointer
must point into the block the image's ABI expects, the block must be per-process so a fork copies it
rather than sharing it, and a guest that writes a TLS variable must not see its parent's write. This is
the first thing in the tree that makes `TPIDR_EL0` mean anything; today it is a value a fixture can
read and nothing more.

## The steps, in the order I would take them

1. **The refusal contract, and the census that chooses the strategy - no behaviour change.** A body the
   engine cannot find is refused with its address and the reason; `maabar-census` grows a mode that
   prints, for a given image, the body count each strategy finds: symbols, unwind tables, and a linear
   sweep. The numbers for the busybox image go into this document before any loader change, because a
   sweep that finds the same count as the unwind tables is an argument for the sweep and a sweep that
   finds thousands more is an argument that it is guessing. The sweep's report also says, per segment,
   how many of its entry points were reachable from another body by a direct branch or call - a body no
   path reaches and no symbol names is the one a sweep invents.
2. **The fixed-address proof, which is a test and not a code path.** An image linked at busybox's own
   numbers - `0x400000` and `0x5c9850`, entry `0x400580` - whose guest reads a word at its own
   absolute address and checks the byte the loader put there. If the loader already places at `vaddr`,
   this test passes the first time it runs, and that is the point: it turns "already there" from a
   reading of the code into something the suite would notice if it stopped being true.
   **A note for whoever writes the next TLS fixture, because it cost a red run here:** the linker
   garbage-collects TLS sections nothing references, and an image without `PT_TLS` gets no block, so a
   guest reading `TPIDR_EL0` reads zero - the same symptom as a broken thread pointer, in the wrong
   repository. `guest/tls_from_tpidr.rs` needs `--no-gc-sections`, and the commit that added it says so.

3. **The TLS proof, in the same shape.** A fixture with a `PT_TLS` block of busybox's size (40 bytes of
   image in a 152-byte block) that writes a thread-local, forks, writes it again in the child, and
   checks the parent's value is unchanged - and that the thread pointer is set before the first guest
   instruction, which is what `exec.rs:671` does today.
4. **The seam.** When a Barzek rev is published whose code map takes FDE starts, move the pin and pass
   the unwind tables through. Symbols still win where they exist; the unwind tables answer where they
   do not; the refusal names whatever is left. This step is a pin move and a call-site change, not a
   parser.
5. **The acceptance number.** `busybox-static` prints its applet list and exits 0. It proves the loader
   found bodies without symbols, placed the image at its own addresses, and set up TLS before `main` -
   glibc-static keeps `errno` in TLS reached through `TPIDR_EL0` and touches it before `main`, so a
   binary that prints anything has already proved the thread pointer and the initial block. The next
   target after that is `busybox sh -c 'echo hi'`, which needs milestone 17's scheduler as well.

## What the body count buys, and what it costs

When the engine's map took an FDE range only if the body it sliced decoded to a terminator, the
pinned busybox image gave **9,368** bodies. With the FDE authoritative for a function's start and
length - and with a body cut at its call sites naming the target of every direct branch the cut
separated from its target - the same image gives **23,518**.

The rise is not the loader: bodies that were silently missing are now named, which is the difference
between a function that did not run at all and one that runs. 85 FDE ranges that used to be dropped
are now bodies, and the rest of the rise is cuts: a function whose loop contains a call is now a
handful of pieces that dispatch to each other.

That is the cost worth writing down with the number: **23,518 regions over 1,796 functions is about
thirteen pieces per function**, and each piece is its own translated block with a dispatch at every
cut. It buys functions that never ran before, and it makes block chaining worth more than this plan
assumed, because most of those dispatches are a chain that could be a jump. The next performance
work should start there, with that ratio in hand rather than an intuition.

## The discovery case: a musl binary names almost nothing

The seam covers glibc: the pinned busybox image names 23,518 bodies from its unwind tables. It does
not cover musl, and the corpus now has the measurement in six kilobytes - `guest/corpus/hello-nosym`,
a four-line C program whose correct behaviour is known (`hello from arm64`, exit 42):

```
$ ./target/debug/maabar-census guest/corpus/hello-nosym
2 bodies, 5 words, 0 refused (0.00%)
$ cargo run -q -p maabar-core --example codemap -- guest/corpus/hello-nosym
base 0x0 | fde ranges 1 | symbols 0
bodies 2
```

**Five words named out of a 4,184-byte executable segment** - about 1,046 words - and the entry point
at `0x1010280` is not one of them, which is why the run stops before its first instruction. musl
registers one FDE range for unwinding; glibc registers 1,796 for a much larger program. So body
discovery from an entry point is not an optimisation for musl, it is the only thing that will ever
make one of its static binaries run.

### The three strategies, measured before any is chosen

`maabar-census` grows a mode that reports, for one image, what each strategy finds:

1. **Entry point and `.plt`.** Start at the image's entry, decode forward, and follow direct branches
   and calls to new starts until nothing new is reached. A `.plt` stub is a start of its own: its
   branch is through a register, so nothing else will find it.
2. **Symbols and unwind tables**, which is what the loader does today: 2 bodies here, 23,518 on the
   pinned busybox.
3. **A linear sweep** of the executable segments, decoding from each aligned offset, with the count of
   how many of its entry points are reachable from another body by a direct branch or call. A body no
   path reaches and no symbol names is the one a sweep invents, and the raw count alone cannot tell a
   real function from a word in the middle of one.

The numbers for `hello-nosym` go into this document before the strategy is chosen. If following the
entry reaches the same starts a sweep finds, the sweep adds nothing and the cheaper strategy wins; if
it reaches far fewer, the sweep is guessing and the difference is the guess.

### What the plan is, in order

1. **The census mode, and the numbers.** No behaviour change: three counts per image, on
   `hello-nosym` and on the pinned busybox.
2. **Entry-following**, behind the same seam the unwind tables use: `Image::function_bodies` asks the
   engine, then the symbols, then this. `hello-nosym`'s run gets past its entry.
3. **The refusal names the case.** A call to an address with no body says whether it is inside a known
   body's range, between two of them, or past the last - three different bugs that today read the same.
4. **`hello_from_arm64_without_symbols` un-ignored** when it prints. That test is the acceptance
   number for the whole strategy, and it is a program whose right answer was written down before the
   work started.
5. **The sweep only if the numbers ask for it**, with its reachability count reported beside it.

## What this invalidates

**Every body count in the tree.** `docs/STATE.md` records `bodies=4263 translations=212` for
`hello_aarch64`, and the census and probe scripts print body counts. If the loader's body discovery
changes - even for images that carry symbols - those numbers belong to the old discovery and must be
re-measured, not compared. The safe rule: any number in this repository that counts bodies is a number
about the loader, and it moves when the loader moves.

**The address space's layout numbers.** Today the image is placed where the loader decides; after step 2
an `ET_EXEC` image is placed where it says. Any test that asserts a base address, a heap start or a
mapping top for an image that names its own addresses is measuring the old behaviour.

**Nothing about syscalls.** No call is added or changed in this milestone, so the syscall census, the
socket work and the fork work are untouched - and if the busybox run stops on a syscall after step 3,
that is a new finding rather than a regression, and it is the next wall to measure.

## What would make this the wrong plan

If the seam never arrives, step 4 never lands, and steps 1 to 3 leave the tree with a refusal that
names its reason, a fixed-address path and working TLS - useful, but the acceptance number never turns.
That is the stopping point and it is worth taking, because each of those three is a real gap that a
PIE image would hit next.

If `busybox-static` turns out to need a call the engine refuses before `main` - `set_tid_address`,
`set_robust_list`, `rseq` and the other startup calls glibc makes - then TLS and bodies are necessary
but not sufficient, and the acceptance number moves behind that call. The first run after step 3 says
which, and that answer is worth more than the plan's opinion about it.

If a future target is dynamically linked, none of this is enough on its own: it needs a loader for
`PT_INTERP`, which is a different milestone and a much larger one.

## The walk, measured

`crates/maabar-core/examples/bodyscan.rs` asks one image three questions and prints the
answers, so the strategy is chosen by a number rather than by preference. Run at this head:

| image | tables name | entry-following | a sweep would call |
| --- | --- | --- | --- |
| `guest/corpus/hello-nosym` (musl static, 6,192 B) | 2 bodies | 87 starts, 754 words | 1,042 starts, 289 unreached |
| `/tmp/busybox-arm64` (glibc, 1,846,504 B) | 23,518 bodies | 7,778 starts, 66,084 words | 366,745 starts, 300,734 unreached |

A sweep on busybox invents 300,734 body starts that no path from the entry point reaches
and no table names, twelve times the bodies the tables do name. That is the sweep, ruled
out by measurement. Following the entry point finds a third of what the tables name on
busybox, which is why it runs only over what the tables left out - and on the musl fixture,
where the tables name two places and the entry point is neither of them, it is the only
source that names where the image starts.

`Image::function_bodies` now does exactly that: symbols, then the engine's unwind tables,
then the walk over whatever the tables left uncovered, merged by address so a body a table
named keeps its place and its extent.

What it does not do yet: the walk stops at a register branch, so a body reached only
through a PLT slot or a jump table stays unnamed. On the musl fixture the run now enters
the entry body and stops at a branch to `0x10102a0`, eight instructions in - a target the
walk did not name. That is the next thing to read, not a loader question.

## What the walk still misses

The first green step of discovery moved the musl fixture's stop four times, and each stop
named one thing the walk had dropped:

| stop | what it was | fix |
| --- | --- | --- |
| `0x10102a0` | target of a `tbz` at `0x101048c` | follow `TestBitBranch`, which the walk's match was missing |
| `0x10104b4` | fall-through after a `cbz`, inside a run another body had already walked | every start gets its own body, cut at the next start |
| `0x10105b4` | fall-through after a `cbz` that the engine hands back to | a map entry at the word after any branch that comes back (`b.cond`, `cbz`, `tbz`, `bl`) |
| `0x101088c` | the instruction after the call at `0x1010888` | not fixed: the walk never covered that address |

The first three are fixed with tests. The fourth is the shape of the remaining work and it
is not a walk bug of the same kind: the address is one the *engine* hands the run back to,
and a static walk cannot know it without walking the callee and coming back. That is what
lazy discovery at the refusal site is for - the runtime names the exact address it is
missing, so the loader can discover that one body then, instead of trying to predict every
address in advance. The static walk is the cheap half that gets a binary started; the lazy
path is the half that gets it finished.

## Extents and the engine's cache

The three fixes above changed what a body's extent is: `0x10104b4` and `0x10105b4` both
split runs that used to be one. Nothing in this tree keys on extent except the discovery
code itself - a grep over `crates/` finds `bytes.len()` only in the examples and in
`discover.rs` - and Maabar does not use the engine's `CodeCache` at all. If it ever does,
the key already covers this: `CodeCache::for_translator` keys on the function's offset and
size, and its own test at `code_cache.rs:467` asserts that a same-offset, different-size
entry misses. So an extent change cannot hit a stale plan, and `TRANSLATOR_CACHE_VERSION`
is not this repository's to bump.

## The price of a map rebuild, measured

Lazy discovery at a refusal site has one candidate mechanism: discover the missing body,
rebuild the map with it, construct a fresh `TranslationRuntime`, and resume. Two things
decide whether that is affordable, and both are numbers rather than opinions.

**The rebuild cost was ours, not the engine's.** `entry_segments` asked "does this address
fall inside some body" and "which body holds it" with a linear scan of the whole body list,
once per start: on the pinned busybox that is 23,518 bodies times 23,518 starts, and one
map rebuild measured **8,791 ms**. Replacing the scan with a binary search over bodies
sorted by address - one index, built once - brings the same rebuild to **176 ms** on the
same image at the same head. A 50x difference in a function nobody had timed, found by
measuring before designing.

**Keeping the runtime alive is not available.** `CodeMap::insert` takes `&mut self`, the
runtime owns its map by value, and it exposes no mutable accessor, so a map that grows
while a runtime lives would be an engine change. The measured alternative is the rebuild.

**So the mechanism is: rebuild per discovery, with the cost bounded.** At 176 ms per
rebuild a program that triggers a handful of discoveries pays well under a second; the
bound on discoveries per run is what keeps a pathological guest from paying it a thousand
times, and a run that hits the bound says so rather than looking like a property of the
program.

**What a fresh runtime costs on top** (`runtime.rs:280`): it derives nothing from the map -
no index, no counter - but it starts with an empty translation cache, so every discovery
re-translates the bodies the run had already executed. That is why the equivalence test
below asserts the final state rather than the translation count: a different count is the
expected price, a different result is a bug.

## Lazy discovery at the refusal site

The static walk gets a binary started; this gets it finished. When the run stops at an
address the map cannot enter, the run names that address - `CannotResume` from Maabar's own
resume check, or `CallTargetOutsideImage` / `NoBodyAtAddress` / `InvalidBranchTarget` from
the engine - and the loader discovers the one body there instead of trying to predict it.

Measured on `guest/corpus/hello-nosym` at this head: **eight discoveries, and the program
runs to its end and prints `hello from arm64`**. It exits 1 rather than 42, which is the
next defect: the value on the exit path is not `main`'s return, so the chain across a
discovered body is not yet the chain the program had.

The invariant, also written in the module header beside the code:

- the map is owned by the run; no other part of the crate may add a body;
- only the refusal path adds one - nothing discovers speculatively;
- the addition happens between units, never inside a translation, because a refusal is
  already the boundary where the engine has returned;
- an address is discovered at most once, and a second stop at it is a refusal that names
  it rather than another discovery;
- a run may discover `MAX_DISCOVERIES` (32) bodies, and past that the refusal says the map
  is order-dependent by construction.

A discovery rebuilds the map and constructs a fresh runtime, because the runtime owns its
map by value and `CodeMap::insert` needs `&mut self`. That costs 176 ms on the pinned
busybox and re-translates what the run had already executed, which is why the bound exists.

Still to do, in order: the equivalence test (the same guest with the bound at 1 and at a
bound that never binds must end in the same registers, memory and status - the counts may
differ, the result may not), and the reentrancy test written before its guard.

## The last 16 bytes before the exit status

Measured before the pointer seeds were in the walk, when `hello-nosym` printed its line
through six discoveries and exited 1 instead of 42. The value on the exit path was wrong
because `main`'s frame was wrong, and the frame was wrong by one 16-byte push. This section
is kept as the reasoning that led to the fix; the numbers in it are the numbers of that
head, not of the current one. Measured by comparing the run's own entry log against a map
that already holds every decodable word (a temporary diagnostic, never shipped):

| | discovery | map holds everything |
| --- | --- | --- |
| entry into `main` | `0x1010afc`, sp `0x7ffeffffffd0` | `0x1010b00`, sp `0x7ffeffffff90` |
| entries before the first syscall | 4 | 2 |

Two facts make this narrow. `0x1010a04` and `0x1010afc` both open with
`str x30,[sp,#-48]!`, so the entry address is not the difference; the caller's stack is.
And the chain entered at `0x101088c` - the instruction after the `svc` at `0x1010888` -
ends its part of the run with `sp = 0x7fff00000000`, which is the value `main` is then
entered with, while the uninterrupted path reaches `main` with that value minus 64.

So between the end of that chain and the call into `main`, 64 bytes of stack are reserved
in one path and not the other. Discovery treats every refusal target as a function entry;
that is right for a call target, and wrong for a continuation - a return address after a
supervisor call, or a branch into the middle of a body - because the enclosing frame's
arithmetic belongs to a body whose extent the walk may not know yet.

**A correction worth keeping:** the engine's `--trace` is reset by every discovery, because
a fresh `TranslationRuntime` starts with no trace buffer. A trace read at the end of a run
covers only the entries since the last discovery, so it cannot be compared across
configurations. The entry log Maabar keeps itself is the thing to compare, and that is what
the table above uses.

## The walk starts from the image's own pointers

A stripped image names almost nothing, but it still holds the addresses of the functions it
means to call: `.data.rel.ro`, `.init_array` and the GOT are full of pointers into the text.
`discover::pointer_seeds` reads every aligned eight-byte word of a non-executable segment
that lands inside an executable one, and `discover::bodies_from_seeds` walks the entry point
and every seed in one pass, sharing the words already decoded so the cost is the text plus
the seeds rather than their product. A body a table named keeps its place and its extent;
the walk only adds what the tables left out.

Measured during this milestone, debug build, with `cargo run -p maabar-core --example bodycost`.
The head it was measured at is not in this repository any more, so these are the numbers as
recorded then:

| image | seeds | bodies | words | map build |
| --- | --- | --- | --- | --- |
| `hello-nosym` (musl) | 7 | 103 | 762 | 1 ms |
| `busybox-arm64` | 1,147 | 39,817 | 312,230 | 404 ms |

`hello-nosym` now runs to the end the program names: it prints `hello from arm64` and exits
42, in 850 steps and 13 translations, against exit 1 before. Busybox's map grew from 23,518
bodies and 176 ms before the walk to 39,817 bodies and 404 ms: the walk adds 16,299 bodies and
228 ms to a distribution image's map.

The first version of the merge scanned the table's bodies for every walked body and took
2,452 ms on busybox. Sorting the table's ranges once and binary-searching them took the
same merge to 404 ms, which is the number above. A merge is not worth a scan per body when
the walk names tens of thousands of them.

## Who may write the map: the fork path is a hole in the invariant

`run_loop` takes `bodies: &mut Vec<FunctionBody>` and `segments: &mut Vec<Segment>`, and the
fork path calls `run_loop` again for the child with those same two. So the child runs inside
the suspended parent, and a discovery in the child writes the parent's `bodies` and
`segments` while the parent's own `runtime` - which the child does not share - keeps the map
it was built with. The parent resumes with `segments` that name a body its map does not
hold.

**Forced, at this head, and it holds.** `guest/bin/fork_child.elf` with its three section
header fields zeroed is the same program without symbols, so its bodies come from the code
map and the walk, and its child's first call is one the map does not hold. The child
discovers `0x21029c` into the parent's body list - its own discovery counter starts again at
one - while the parent is suspended, and the parent still prints `child` and exits 9, the
status it uses for "I read the child's bytes and my memory is my own". Six would mean the
child's store reached it.

`a_discovery_in_a_forked_child_leaves_the_parent_its_own_run` is that test. It also asserts
that a bound of zero stops the fixture, so it is not passing on a run that never refused
anything. No guard was added, because none is needed yet: the parent's runtime keeps the map
it was built with and the shared `bodies` and `segments` only grow, so the parent's next
refusal at an address the child added is a repeat that rebuilds the same map. What would
break it is a discovery that *removes* or re-extents a body the parent's map already holds,
and nothing does that today.

## Busybox's next stop is a two-register `LD1`

With the map holding 39,817 bodies, busybox stops at guest `0x403030` on the word
`0x4c40a021`, twelve entries and 74 translations in, after ten syscalls. The words around it
are a NEON `memset`: `and x1, x0, #-64` at `0x403024`, a `movz`/`movk` pair building the
fill constant, then vector duplicate, compare-to-zero and and/or. Busybox's `memset` is a
NEON routine, so this is on the path of anything that zeroes a buffer.

**What the word is.** The encoding is the no-offset class of `LD1 (multiple structures)`,
`0 Q 001100 0 L 0 mmmmm opcode size Rn Rt`. ARM's A64 instruction set names opcode `1010`
the two-register variant, with the second register at `Rt + 1` modulo 32 and `size = 00`
meaning `.16B`. This word has `Q = 1`, `L = 1` (load), `Rm = 0` (no post-index), `Rn = 1`,
`Rt = 1`, so it is `ld1 {v1.16b, v2.16b}, [x1]`. Source: the ARM A64 instruction set entry
for `LD1 (multiple structures)`, "Encoding for the Two registers variant - Applies when
(opcode == 1010)".

**What the engine has.** At `maabar-pin-4` the decoder takes one register only:
`word & 0xffff_fc00 == 0x4c40_7000`, which is opcode `0111`, and `VectorLoadStructure`
carries a single `rt` and `bytes: 16`. The interpreter reads sixteen bytes into one vector
register; the lowering copies one sixteen-byte helper result into one vector register and
advances the base by `bytes`. Nothing in the instruction can name a second register.

**How big the gap is.** Counted over busybox's executable segment (444,466 words), inside
the multiple-structure class alone (`0x0c`/`0x4c` top byte, bit 23 clear), 223 words carry
that class's opcode field: **17** are opcode `0111`, the one-register form the engine
decoded, and **1** is opcode `1010`, the two-register form it did not - the word at
`0x403030`. The rest of the class is the three- and four-register forms and the store
variants, which nothing on this path has reached.

A correction worth keeping: an earlier version of this section said "24 one-register words
and 8 two-register words". Those counts were taken over the multiple-structure class *and*
the single-structure class beside it (`0x0d`/`0x4d` top byte, 266 words), because the mask
that produced them fixed neither the top byte exactly nor bit 23. The numbers above are the
ones the decoder's own masks give, and each one names the class it counts.

**What the two-register form needs.** A second register on the instruction, thirty-two bytes
read (base into `Rt`, base plus sixteen into `Rt + 1` modulo 32), a base that advances by
thirty-two, and a fault on the second half that must not write the base back. That is engine
work in `translation-core`, so it is a new Barzek tag and a pin-5, not a Maabar commit.

## How far the next class of work extends

The stop after the two-register `LD1` is `0x4e22bc20` at `0x403048`: the Advanced SIMD
three-same group, `0 Q 001110 size 1 Rm opcode 1 Rn Rd`, with `U = 1`, opcode `10111`, size
`00`. That is `bif v0.16b, v1.16b, v2.16b`, and the decoder has no variant for it, so it is
refused at decode time rather than at lowering.

The class is much larger than the one instruction. Counted over the same 444,466 words,
busybox carries **1,062** three-same words across 32 opcodes. Of those:

| | words |
| --- | --- |
| refused by the decoder | 942, over 29 opcodes |
| decoded but not lowered (`Sqadd` 20, `Cmeq` 17, `Cmhs` 17, `Bic` 3) | 57 |
| runnable today | 63 |

So the `bif` is one word of a group where 999 of 1,062 words stop the run. That is a
different shape of work from the two-register `LD1`: the `LD1` was one encoding the engine
was missing in a class it already had, while the three-same group needs the vector
operations themselves - the `Bit`/`Bif`/`Bsl` family, the compares, the saturating adds -
each with its own interpreter arm, lowering and test. Choosing the next milestone on
"whatever busybox hits next" would pick `bif` and discover the other 28 opcodes one run at a
time.

## The cache version is part of a lowering change

`TRANSLATOR_CACHE_VERSION` goes from 90 to 91 for the two-register `LD1` and for `BIC`,
because both change what the translator emits for an entry address that is already in the
key. A block cached under the old lowering would otherwise keep answering with the old
result after the upgrade, and a wrong number in a program is worse than a rebuild.

The bump is not a formality to satisfy: it invalidates **every** cached block on the machine,
not only the ones that use the new instructions, because the key names the entry and the
version rather than the bytes the entry now produces. That is the correct cost - the
alternative is a cache that silently mixes blocks from two lowerings.

The gate that caught this is `scripts/check.sh`, which runs the docs index, the registered
figures, `cargo fmt --check`, clippy with warnings denied, the test suite and a bench build.
It is run before a bundle is cut, because `cargo test` alone answers a different question:
the suite was green while the cache version was stale, and green is not the same as correct.

