# What building against the engine turned up

**Findings 1 to 8 were measured at Barzek `b150ae1`; 9 and 10 at `c1521ef`. Findings 1 to 3
were written on 26 December 2026 while building milestone 1; 4 to 7 on 28 December 2026 while
building milestone 2; 8 on 28 December 2026 while building milestone 3; 9 and 10 on 28 December
2026 while building milestone 4.**

Ten findings, in the order they cost time. Each is a fact about the engine as it is today,
not a complaint: two are worth fixing because a consumer hits them on the first real program,
and one is a request that would make the emulator's reports exact.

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

## 9. An exception carries no address, so a returning syscall cannot be answered

A block that executes `SVC` leaves with fault code 4 and the immediate, and the register file as
it stood. What it does not leave is the address of the instruction, and the interpreter's
`GuestException { kind, immediate }` does not carry one either. Without it, an emulator that
answers a call cannot resume the guest: it would have to guess where the instruction was.

The emulator locates the instruction by matching its encoding in its own bodies, which is enough
for a report and not enough for resumption, because the match is only unique while the image
contains one such instruction. So `exit` and `exit_group` are answered, since they end the run,
and everything else is refused by number:

```text
$ maabar guest/bin/syscall_write.elf
maabar: unimplemented supervisor call 64 at _start (0x210190)
```

What would close it: the guest address of the exception instruction in `GuestContext` beside
`exception`, and a way to enter a block at an address that is not a body start, so the emulator
can continue at the instruction after the `svc`. With those two, the syscall table becomes a
table rather than a boundary.

## 10. The runtime translates direct calls on demand, and refuses a bare register target

`TranslationRuntime` translates a call target when it first executes and keeps the chain in one
host frame. Measured on this repository's fixtures, through the runtime directly:

- A direct call that leaves the body needs no help from the loader: a map of whole bodies, with
  no split at the call site, runs `sum_bl` to 55 in one translation. The engine follows the
  call's continuation itself.
- A call through a register is refused at translation whether or not the runtime is used:
  `IndirectCall { mnemonic: BLR, register: 2, offset: 16 }`, fault 3, and nothing translated. The
  engine resolves an indirect call only from a slot the map recorded (`CodeMap::insert_slot`),
  which is the PLT shape; a target that arrives in a bare register is refused by design.

The second point corrects a claim worth writing down: adopting the runtime does not, by itself,
make a function-pointer call run. It would remove the one-bad-word-stops-the-image problem, since
call targets are translated only when they execute, and it would let a PLT-shaped call resolve.

One property of the runtime lands on the caller: `TranslationRuntime::call` sets the chain's step
allowance itself (`context.steps = MAX_EXECUTION_STEPS`), so a caller-supplied budget cannot be
honoured through it. The emulator's `run_image_with_budget` would have to go, or the dispatcher
loop would have to be written on the caller's side against `runtime.entry`, which is `#[doc(hidden)]`
test support.
