# Milestone 4: the syscall boundary

**Built and measured 28 December 2026, engine commit `c1521ef`, Rust 1.101.0, x86_64 Linux.**

The engine no longer treats an exception instruction as something it cannot decode. It decodes
`SVC`, `BRK` and `HLT`, and when a block executes one it leaves with a fault code of its own,
the instruction's immediate beside it, and the guest register file exactly as it stood. It ships
no syscall table on purpose: what a call means is the machine's decision, and the machine is
Maabar.

So this milestone is the machine's answer, and it is deliberately short: two calls are answered
and every other call is refused by number.

## What the engine hands over

Three fault codes, measured from running blocks rather than read from a header, because the
engine exports only its memory and step-budget constants:

| Code | Meaning | Fixture |
| --- | --- | --- |
| 4 | `SVC #imm`, a supervisor call | `guest/exit_status.rs` |
| 5 | `BRK #imm`, a breakpoint | `guest/breakpoint.rs` |
| 6 | `HLT #imm`, a halt | `guest/halt.rs` |

The immediate comes back in the context, and the register file is untouched, so the emulator
sees the guest's `X8` (the call number) and `X0..=X5` (its arguments) as the guest left them.

## The two calls that are answered

`exit` (93) and `exit_group` (94) end the run with the low byte of `X0` as the status, which is
what the kernel does with it:

```text
$ maabar guest/bin/exit_status.elf
entry _start at 0x210180, unit of 1 bodies: _start
backend translator, 1777 bytes of x86_64, fault SupervisorCall
exception: svc #0 in _start at 0x210188
x0 = 42
exit 42
```

and the process exits 42, so a caller can read the guest's status from the shell.

These two are not a convenience: they are the only calls that can be answered without resuming
the guest afterwards. Every other call returns to the instruction after the `svc`, and that is
the gap below.

## Every other call is refused by number

```text
$ maabar guest/bin/syscall_write.elf
maabar: unimplemented supervisor call 64 at _start (0x210190)
```

`write` is refused, not faked. The alternative would be to run the guest on from wherever the
emulator guessed the instruction was, and a wrong guess there is a wrong program, not a wrong
message. The refusal names the number, the body and the address, which is what a person needs to
know that the machine stopped at the edge of what it implements rather than misbehaving.

## A breakpoint and a halt are reported, not answered

```text
$ maabar guest/bin/breakpoint.elf
backend translator, 1741 bytes of x86_64, fault Breakpoint
exception: brk #7 in _start at 0x210180
x0 = 0
```

A halt is the same shape with `fault Halt` and `hlt #0`. Neither ends a process, and neither is
an error: they are stops, and the run reports them as stops.

## Where the address in the report comes from

The engine reports the kind and the immediate and not the address of the instruction, so the
emulator builds the word the instruction must be (`0xd4000001 | imm << 5` for `svc`,
`0xd4200000` and `0xd4400000` for `brk` and `hlt`) and looks for it in its own bodies. That is
matching, not decoding, and it is the same technique the refusal report already uses. One match
is the address; several matches are reported as candidates and the address is left unset, because
picking the first would be a guess.

## The thread pointer now works

Milestone 3 ended on a sentinel: `MRS Xt, TPIDR_EL0` read a constant zero, so a guest could not
find the block the loader built. The engine now reads the thread pointer from the guest context
(`d2081d9`, #218), so the emulator sets it from the loader's block and the same fixture that used
to return zero returns the pointer:

```text
$ maabar guest/bin/thread_pointer.elf
backend translator, 1207 bytes of x86_64, fault None
x0 = 140733193318400
```

`140733193318400` is `0x7ffefffef000`, the pointer the layout prints for that image's 8-byte
block. The test that asserted the zero is now the test that asserts the pointer.

## What the pin bump cost

An indirect call used to fall through to the interpreter and still return the right value. At
`c1521ef` the engine refuses it when the unit is translated, because indirect calls are resolved
by the engine's runtime, which the emulator does not use yet:

```text
$ maabar guest/bin/sum_blr.elf --arg 0 --arg 0 --arg-symbol accumulate
maabar: engine: indirect call `BLR` through X2 at code offset 16: the engine cannot resolve a register target
```

That is a real loss and it is recorded rather than hidden. What would restore it was measured
rather than assumed, by running the two fixtures through `TranslationRuntime` directly:

- A **direct** call that leaves the body works, with the map holding whole bodies and no split at
  the call site: `sum_bl` returns 55 through the runtime in one translation.
- A call through a **register** is still refused at translation, runtime or not:
  `IndirectCall { mnemonic: BLR, register: 2, offset: 16 }`, fault 3, no translation made. The
  engine resolves an indirect call only when the target comes from a slot the map recorded, which
  is the PLT shape, so a function pointer in a bare register is out of reach either way.

So the runtime is worth adopting for on-demand translation, and it would remove the
one-bad-word-stops-the-image problem, but it does not by itself make a function-pointer call run.
The other obstacle is unchanged: `TranslationRuntime::call` fixes the chain's step allowance, so a
caller-supplied budget cannot be honoured through it. Both are in `docs/ENGINE-FINDINGS.md` as
finding 10.

## What this milestone does not claim

- Two calls out of the AArch64 Linux table. No `write`, no `read`, no `mmap`, no `brk`, no
  signals, no `errno` handling, no restart semantics.
- No resumption. A call that returns to the guest cannot be answered until the engine reports
  where the exception instruction was.
- No process model. `exit` ends the run; there is no process table, no parent, no wait status
  encoding beyond the low byte.
- `ret` from the entry body is still the end of the run, as it has been since milestone 1, and it
  is not reported as an exit.

## The tests

`cargo test --workspace`, 31 tests: 26 from milestones 1 to 3 and five in
`crates/maabar-tests/tests/syscall.rs`.

- `an_exit_status_comes_from_a_supervisor_call`: fault code 4, `svc #0` at `_start + 8`, one body
  carries the word, status 42.
- `a_supervisor_call_the_emulator_cannot_answer_is_refused_by_number`: `write` (64) refused with
  the body and the address in the message.
- `a_breakpoint_is_reported_with_its_own_kind_and_immediate`: code 5, `brk #7`, no exit status.
- `a_halt_is_reported_with_its_own_kind`: code 6, `hlt #0`.
- `an_instruction_both_backends_refuse_is_reported_with_its_symbol`: `adr x1, .` refused with
  `_start`, its address and the word `0x10000001`.

Milestone 1's refusal test changed with the pin: `sum_blr` is now refused at translation, so the
test asserts the engine's `IndirectCall` by mnemonic, register and offset instead of asserting a
value that came back through the interpreter.
