# Milestone 5: the engine's runtime

**Built and measured 28 December 2026, engine commit `c1521ef`, Rust 1.101.0, x86_64 Linux.**

Milestone 1 built the seam around a translation unit: the emulator handed the engine every body
in the image at once and the engine translated the lot. The engine now ships a runtime that
translates a call target when it first executes, and this milestone puts the emulator on it.

The claim is three sentences.

- A run is a code map of the image's bodies and one entry address; the runtime translates a
  target when the chain reaches it, so a body nothing reaches is never translated.
- A call that goes through a slot the loader bound resolves, which is the shape a PLT stub has.
- A real image now reaches the engine. Before this milestone it did not: its symbol table asks
  for two things the code map refuses, and the loader settles them.

## The code map, and what the symbol table asks for

The static `aarch64-unknown-linux-musl` image from milestone 2 has 937 function symbols over 936
addresses, and 75 places where a declared size disagrees with the address of the symbol that
follows it. Both are ordinary: a folded generic instantiation leaves several names on one body,
and `.size` is a hint rather than a fact.

The loader now settles both the way a kernel does. One address is one body, named by the first
symbol at it, and a declared size stops where the next symbol starts. Without that, the image
never reached the engine at all:

```text
$ maabar hello_aarch64
maabar: guest code at 0x22dc68 does not fit the code map: the region at 0x22dc68 overlaps a region already in the code map
```

and with it, the run gets as far as the engine's own limits:

```text
$ maabar hello_aarch64
maabar: _start refused by the engine at 0x224964: unsupported ARM64 register X31 at code offset 20
```

which is the same refusal milestones 2 to 4 recorded, now reached through a code map rather than
through a unit of every body.

## A direct call needs nothing from the loader

The first question this branch had to settle was whether the loader has to split a body at its
call sites, because the engine's dispatcher enters only an address the map names as a body and a
caller returns into the middle of its own body. Measured, it does not: with the map holding whole
bodies, `sum_bl` runs to 55 in one translation.

```text
$ maabar guest/bin/sum_bl.elf
entry _start at 0x210180, code map of 2 bodies: _start, accumulate
runtime translated 1 target(s), fault None
x0 = 55
```

One translation is the whole story: the caller, its callee and the return are one unit, entered
once.

## The allowance belongs to the engine

`TranslationRuntime::call` sets the chain's step allowance itself. The emulator used to take a
budget from its caller and hand it to the interpreter, and that function is gone, because it
could not be honoured through the runtime. `the_engine_sets_the_chain_allowance` measures it: a
context carrying three steps still runs the whole unit, and comes back with the engine's
allowance, not with three.

## A call through a slot

A call through a register is refused, unless the target comes from a slot the map recorded. That
is the PLT shape: `adrp`, `add`, `ldr` through the address they compute, then a branch through the
register the load wrote. `guest/plt_call.rs` is exactly that, and the emulator now has a way to
bind the slot: `--slot SLOT=SYMBOL`, both names resolved from the image's own symbol table.

Unbound, the refusal is precise and names the address:

```text
$ maabar guest/bin/plt_call.elf
maabar: engine: indirect call through the GOT slot at 0x220218, which holds no address: the loader did not bind it, and lazy binding is refused rather than emulated
```

Bound, the call runs:

```text
$ maabar guest/bin/plt_call.elf --slot slot=accumulate
entry _start at 0x2101d4, code map of 3 bodies: _start, accumulate, _RNvCs3G7pDRQHpOl_7___rustc17rust_begin_unwind
runtime translated 1 target(s), fault None
x0 = 55
```

The fixture is linked with `--no-relax`. Without it `lld` turns the `adrp`/`add` pair into
`nop`/`adr` when the target is close, and `ADR` is not decoded (finding 5), so the call would
never reach the slot at all. That is the same gap as milestone 2, with a workaround that belongs
to the fixture rather than to the emulator.

## A refused call target is still named

The unit path fell back to the interpreter when the translator refused a word. There is no
fallback now, so the refusal is the run's answer, and it is attributed to the body it came from:

```text
$ maabar guest/bin/sum_blr.elf --arg 0 --arg 0 --arg-symbol accumulate
maabar: _start refused by the engine at 0x210190: indirect call `BLR` through X2 at code offset 16: the engine cannot resolve a register target
```

The symbol and the guest address are the emulator's, the mnemonic, register and offset are the
engine's, and both are needed to find the instruction.

## What this milestone does not claim

- A call through a bare register is still refused. A function pointer in a register, with no slot
  behind it, is out of reach; the engine resolves only the slot shape.
- No dynamic linking and no lazy binding. A slot is bound by whoever runs the emulator, before
  the run, from the image's own symbols; nothing resolves a symbol at run time.
- No cache across runs. Each run builds its own code map and its own runtime, so
  `Run::translations` counts what that run translated, not what the process has.
- The step allowance is the engine's `MAX_EXECUTION_STEPS`, one million, and the emulator no
  longer offers a way to lower it.

## The tests

`cargo test --workspace`, 39 tests: the 31 from milestones 1 to 4, and eight new ones.

- `a_direct_call_is_translated_on_demand_with_whole_bodies`: 55 in one translation.
- `a_body_the_chain_never_reaches_is_never_translated`: the refused call costs nothing else, and
  the refusal names `_start` and `BLR`.
- `the_engine_sets_the_chain_allowance`: three steps in the context, and the unit still runs.
- `a_slot_the_loader_binds_makes_a_plt_call_run`: 55 through the slot, one translation.
- `a_plt_call_with_no_slot_is_refused_by_the_slot_address`: the refusal names the slot's address
  and says the loader did not bind it.
- `two_symbols_at_one_address_are_one_body`, `a_declared_size_past_the_next_symbol_is_clamped_to_it`,
  `an_image_with_aliases_and_wide_sizes_still_fits_the_code_map`: the three loader rules, on
  images built by hand in the test.
