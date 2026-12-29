# What building against the engine turned up

**Findings 1 to 8 were measured at Barzek `b150ae1`; 9 to 11 at `c1521ef`. Findings 1 to 3 were
written on 26 December 2026 while building milestone 1; 4 to 7 on 28 December 2026 while building
milestone 2; 8 on 28 December 2026 while building milestone 3; 9 and 10 while building milestone 4;
9 revised and 11 written on 28 December 2026 while building milestone 6.**

Eleven findings, in the order they cost time. Each is a fact about the engine as it is today,
not a complaint: two are worth fixing because a consumer hits them on the first real program,
and one is a request that would make the emulator's syscall path cheap instead of merely exact.

## 1. An indirect call's return address is not a unit return address

The first version of the refusal fixture had `accumulate` return normally, to the instruction
after the `blr`. The interpreter rejected it:

```text
B interpreted error: InvalidBranchTarget { target: 4116 }
```

`4116` is `0x1014`, the instruction after the `blr`. `ReferenceInterpreter::compile_unit`
collects `unit_return_addresses` from `BranchLink` instructions only, so a `RET` to the
address a `BLR` left in `X30` is not a legal return, and the run stops.

This is the one that matters most: any program that calls through a function pointer hits it
immediately, and that is exactly the case R-1 exists to serve. The fixture works around it by
having the refused callee return to the host, and `guest/sum_blr.rs` says so at the top. When
the engine registers indirect calls as return sites, the fixture goes back to a plain `ret`
and the assertion on the value does not change.

## 2. A refusal carries no body identity

`translate_unit` returns `UnsupportedInstruction { word, offset }`, where the offset is
relative to the body the word came from, and nothing says which body that was. A single-body
translate has no such problem, and the single-body path even has a better error for the same
instruction: `IndirectCall { mnemonic, register, offset }`, which says `BLR` and `X2`.

The emulator attributes the refusal itself, by matching the four bytes at that offset in each
of its own bodies. That is exact when the word is unique and ambiguous when two bodies carry
the same word at the same offset, and `Refusal::is_ambiguous` reports the second case rather
than choosing. A body address or an index on the error would make the report exact with no
matching at all, and it would let the emulator name the mnemonic and the register instead of
printing a raw word.

## 3. A unit assumes its bodies are contiguous from the entry

The interpreter resolves `ADRP` and register targets against `guest_address + index * 4`,
where the index is a position in the concatenated instruction stream and `guest_address` is
the unit's entry. Branch displacements are not affected: those go through `address_of` and
`pc_of`, which carry each body's real base address. That is correct when the bodies are contiguous and in address order, which
they are in these fixtures. It is not correct for an image whose functions are separated by
data or padding, and a loader that skips an unreachable function would silently move every
later address.

Measured on a real image on 28 December 2026: a statically linked
`aarch64-unknown-linux-musl` hello world (5,130,736 bytes) has 936 `STT_FUNC` symbols in its
executable sections, 927 of them with a declared size, and 38 places where one sized function
ends before the next begins, 152 bytes in total. Maabar hands every body in the image to the
engine as one unit, so an `ADRP` in a body after the first gap resolves against
`entry + index * 4` rather than against that body's own address. The fixtures do not hit it
because they are one or two adjacent functions; a real image hits it on the first function
that reaches its own data.

## 4. There is no exception instruction, so there is no syscall boundary

`svc` is not decoded. A freestanding fixture whose only unusual instruction is `svc #0` is
refused by both backends before it runs:

```text
$ maabar guest/svc.elf
maabar: _start refused by the engine at 0x210190: unsupported ARM64 instruction 0xd4000001 at code offset 16
```

`0xd4000001` is the word at offset 16; the emulator attributes it to `_start` and prints the
guest address. Nothing in the engine produces a syscall exit or any other trap a host could
intercept: a translated block leaves through its return, through a guest fault, or through the
step budget, and the interpreter leaves through its return or an error.

This is the one that decides what the emulator can build next. The syscall milestone cannot
start from this side: there is no instruction a guest can execute that Maabar could catch and
answer. R-2 in the engine's own plan is exactly this, and until it lands a real program cannot
make its first system call.

## 5. `ADR` is not decoded, and `lld` turns `adrp` + `add` into it

The decoder accepts `ADRP` and not `ADR`. A fixture that reaches its `.data` the ordinary way,

```text
adrp x1, table
add  x1, x1, :lo12:table
```

is linked by `lld` as `nop` followed by `adr x1, table` when the target is within a megabyte,
because that pair is exactly what the `ADRP_PREL_PG_HI21` and `ADD_ABS_LO12_NC` relocations
allow the linker to relax to. The image then contains `0xd503201f` and `0x100800a1`, and
`translate_unit` refuses the second:

```text
maabar: engine: unsupported ARM64 instruction 0x100800a1 at code offset 4
```

So the ordinary way a program reaches its own data does not translate at this commit, even
though the unrelaxed pair would. The milestone 2 fixtures work around it by taking the address
of their data in a register, resolved by the emulator from the image's symbol table, which is
also the shape a loader hands a guest. Decoding `ADR` would remove the workaround.

## 6. Register 31 is refused in the `AND`-immediate form, which stops a real `_start`

The static musl image above stops at the sixth instruction of `_start`, and both backends
refuse it the same way:

```text
$ maabar hello_aarch64
maabar: _start refused by the engine at 0x224964: unsupported ARM64 register X31 at code offset 20
```

`_start` is at `0x224950`; the word at `+20` is `0x927cec1f`, an `AND` immediate whose
destination is register 31, the stack pointer. `check_gpr` rejects register 31 for this form,
so the instruction that aligns the stack at process entry cannot be translated or interpreted.
An image built by a normal toolchain aligns its stack there, so no such image runs past its
sixth instruction regardless of what the emulator does with memory.

The site, for whoever fixes it: the logical-immediate decode at
`crates/translation-core/src/arm64.rs:1238` calls `check_gpr(rd)` and `check_gpr_or_zero(rn)`,
while the ADD/SUB immediate form twelve lines above it calls `check_gpr_or_sp` for both. The
architecture allows the stack pointer as `Rd` and `Rn` in the 64-bit `AND`/`ORR`/`EOR` immediate
forms, so those two calls are the whole fix; `ANDS` and the 32-bit forms do not allow it and
should keep rejecting 31. Maabar does not work around this: the emulator has no business decoding
an instruction the engine refuses, and patching the image would prove nothing about a real one.

## 7. A translated guest fault carries no address

`GuestContext::fault` is one `u64`: `1` for a guest memory or branch-target fault and
`STEP_BUDGET_FAULT` for the budget. There is no address and no width, so a translated run can
say that it faulted and not where. The interpreter's error does carry both
(`MemoryOutOfBounds { address, width }`), which is why milestone 2 locates a fault by running
the same unit again through the interpreter on a fresh address space.

Two changes would make the report exact without a second run: an address and a width in the
context next to the fault code, and separate codes for a memory fault and a branch-target
fault, which are currently the same `1`.

## 8. Every system register is a constant, so a loader cannot set the thread pointer

`SystemRegister::value()` returns a compile-time constant, and both backends lower
`MRS Xt, <systemreg>` to that constant: `TPIDR_EL0` and `TPIDR2_EL0` read as zero, `CTR_EL0`
and `DCZID_EL0` as fixed values, the floating-point control and status registers as zero. There
is no system register in `GuestContext`, so nothing the emulator does can change what a guest
reads.

The consequence is that the thread pointer cannot be delivered, and thread-local storage cannot
be found by the code that needs it:

```text
$ maabar guest/bin/thread_pointer.elf
entry _start at 0x210244, unit of 2 bodies: _start, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
backend translator, 999 bytes of x86_64, fault None
x0 = 0
```

That image declares `PT_TLS`, and the loader built an 8-byte block at `0x7ffefffeeff8` with its
pointer at `0x7ffefffef000`; the guest reads 0 anyway.

What would close it: `tpidr_el0` (and `tpidr2_el0`) in `GuestContext`, read by the lowered
`MRS` and written back on return, so a loader or a thread library can set them. The emulator
already carries the rest of the guest state at every boundary; these two are the part it cannot
reach.

**Fixed in the engine at `d2081d9` (#218)**, which is in the branch milestone 4 pins. The thread
pointer is now read from `GuestContext`, the emulator sets it from the loader's block, and the
fixture that used to return zero returns `0x7ffefffef000`. Finding 8 stays here because the
numbers in milestones 1 to 3 were measured before that commit.

## 9. An exception carries no address, and a returning syscall has to find one

A block that executes `SVC` leaves with fault code 4 and the immediate, and the register file as
it stood. What it does not leave is the address of the instruction, and the interpreter's
`GuestException { kind, immediate }` does not carry one either.

At milestone 4 that made a returning call impossible to answer, and the emulator refused every
call but the two that end the run. Milestone 6 measured two ways around it, and both hold:

- **A word only one body carries is its own answer.** The emulator matches the encoding against
  its own bodies, which is exact while the image has one `svc`.
- **When several bodies carry it, the chain is replayed to find out which one ran.** Every
  candidate is replaced in a copy of the code map by a `brk` whose immediate is its index, and
  the chain is entered again from the address the run is at, with the state the call left. The
  guest cannot tell the difference before the instruction that stopped it, so the replay's first
  exception names the candidate. Measured on `write_twice`, where the second call is located from
  the address the first one returned to; the test
  `a_second_call_is_located_from_where_the_run_resumed` fails if the replay starts at the image's
  entry instead.

So a returning call is answerable without an address from the engine. What it costs is the
replay: one extra execution of everything since the last call, per call whose word is not unique,
which is every `svc #0` in a real image. The engine could make that free by putting the guest
address of the exception instruction in `GuestContext` beside `exception`. The other half of the
milestone-4 request is no longer needed: entering a block at an address that is not a body start
was not required, because the loader splits a body after every exception instruction, so the
instruction after a call is always a body start.

## 10. The runtime: what it needs from the loader, measured

`TranslationRuntime` translates a call target when it first executes and keeps the chain in one
host frame. Three properties land on the caller, and all three were measured on this repository's
fixtures rather than read off the engine:

- **A direct call needs no help from the loader.** The dispatcher enters only an address the map
  names as a body, and a caller returns into the middle of its own body, so the engine's own tests
  build that split by hand. Measured, a map of whole bodies is enough: `sum_bl` runs to 55 in one
  translation, the caller, callee and return inside one unit.
- **A call through a register is refused unless the target comes from a slot the map recorded.**
  The engine resolves the PLT shape (`adrp`, `add`, `ldr`, then a branch through the loaded
  register) against `CodeMap::insert_slot`. Unbound, it refuses by the slot's address and says
  lazy binding is not emulated. A target in a bare register is refused by design, so adopting the
  runtime does not make a function pointer run.
- **`TranslationRuntime::call` sets the chain's step allowance itself**
  (`context.steps = MAX_EXECUTION_STEPS`), so a caller-supplied budget cannot be honoured through
  it. Maabar's `run_image_with_budget` was removed rather than left as a parameter that does
  nothing; the test `the_engine_sets_the_chain_allowance` records what the engine does instead.

## 11. A replay is exact, and it is the only cost of an ambiguous call

The replay in finding 9 runs the chain a second time, and the second run writes guest memory as
it goes. That is safe because it writes the same values: the replay is the same guest from the
same state with the same memory, stopped at the instruction that stopped the original, and a
`svc` writes nothing. Measured, `write_twice` produces `ab` on one stream and `cd` on the other
with no duplication, which is what a replay that had leaked a write would not do.

Two limits follow, and both are the emulator's rather than the engine's:

- The replay costs the guest's steps since the last call, so a guest that runs a long way between
  calls pays for it on every ambiguous call.
- A replay can only be taken when the engine can execute the same path again, which is true of
  this emulator because nothing outside the guest changed between the two runs. A guest that read
  a value the emulator changed between the runs would break it; there is no such value yet,
  because nothing but a supervisor call can change one.

## 12. The decoder has no `ADD` (extended register), which is where a real image gets to

With the stack fixed (milestone 8) and the engine's `X31` and fault-address branches in place, the
static musl image runs through `_start` and stops in `__libc_start_main`:

```text
$ maabar hello_aarch64
maabar: __libc_start_main refused by the engine at 0x25e440: unsupported ARM64 instruction 0x8b21cc42 at code offset 24
```

The word is at guest address `0x25e440`, and it is in the image at file offset `0x4e440`:

```text
42 cc 21 8b        little-endian, so the word is 0x8b21cc42
```

Read as encoding fields: `sf`=1, `op`=0, `S`=0, bits 28-24 = `01011`, bit 21 = 1. Bit 21 is what
separates the two families sharing those bits: 0 is `ADD`/`SUB` (shifted register), 1 is
`ADD`/`SUB` (extended register). The remaining fields are `Rm`=x1, `option`=6 (`sxtw`), `imm3`=3,
`Rn`=x2, `Rd`=x2, which is `add x2, x2, w1, sxtw #3` — the form a compiler emits for pointer
arithmetic with a 32-bit index.

What is established: this crate's decoder at `c1521ef` has no extended-register form in this
family; it decodes the shifted-register forms, and the `sxtw`/`uxtw` extension appears only for a
load or store's index register. What is **not** established, and was wrong in the first version of
this finding: that the translator and the interpreter disagree here. They do not — the engine side
measured both at `b547972` and both refuse this word. The first version also called it a
shifted-register form, which bit 21 rules out.

No AArch64 disassembler is available in this sandbox: `objdump` here is x86-64 only and qemu is not
installed, so the reading above comes from the encoding fields rather than from a disassembler. The
bytes are the evidence; the mnemonic follows from them.

## 13. The reference interpreter cannot compile the image, so the differential is closed

Measured at the pinned engine `ab148b0`, on the real image. `--interpret` stops before it runs
anything:

```text
$ maabar hello_aarch64 --interpret
maabar: engine: unsupported ARM64 instruction 0x9e660008 at code offset 12
```

The same word at the same offset was measured at `38b14ff`, where the note also named body `0x2270e4`
as the one holding it.

The word's own fields put it in the floating-point data-processing group: bits 28-24 are `11110`,
which is where moves between a general-purpose register and a vector register live. The decoder at
that commit has no arm for the word, and the refusal is at *compile* time: the interpreter compiles
every body in the unit before it executes one, so it stops on a word the run itself would never
reach - `0x2270e4` is a body the translated run completes without entering.

What that costs, precisely:

- **The backend differential stays closed.** `--diverge` compares the translated path with the
  interpreter for the last body the run entered, and it cannot be trusted while the interpreter
  cannot build the unit. The check that would have caught the `extr` register swap in a minute is not
  available for this image.
- **qemu is the only oracle.** The gate's second and third lines run `qemu-aarch64` 7.2.0
  (`docs/STATE.md`, "The oracle"), which is an implementation that is not ours - which is the
  property that matters - but it answers only what a run *did*: bytes, exit status. It cannot say
  which instruction produced them.
- **The interpreter is still an oracle for the fixtures.** Every freestanding fixture in `guest/`
  compiles and runs under it, so the differential is not closed for the code the tests cover; it is
  closed for libc, which is where the walls have been.

Earlier heads hit the same wall at a different word: `24efc52` refused `0x5ac00308` (`rbit w24`) at
code offset 228, because the whole data-processing (1 source) group is missing from the shared
decoder - `RBIT`, `REV16`, `REV`, `REV32`, `CLZ` and `CLS` with it. So the gap is a family, not a
word, and closing it is engine work rather than a Maabar change.

What would reopen the differential: any arm for the floating-point data-processing group in the
decoder, or an interpreter that compiles a body when the run enters it rather than a unit up front.
