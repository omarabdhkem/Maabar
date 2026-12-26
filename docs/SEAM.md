# The seam

**Written 26 December 2026, before the code that follows it. Measured at engine commit
`b150ae1`.**

Two projects, one boundary. Barzek translates; Maabar is the machine the translated code
runs inside. The split is not a matter of taste: it is what keeps the engine free of
program-shaped concepts and what lets the emulator be a program-shaped thing.

## Who owns what

| Maabar | Barzek |
| --- | --- |
| reads the ELF, maps its segments, holds the symbol table | decodes ARM64 words |
| decides which bodies make up a unit and where it is entered | lowers a unit to x86_64 or to an interpreter plan |
| hands the engine a starting guest state and takes back the ending one | keeps the guest register file inside the block's own frame |
| names a refusal by symbol | reports the offending word and its offset |
| will own syscalls, the device and file model, and threading | owns the code cache and W^X executable memory |

## What Maabar asks the engine for

Everything Maabar uses is engine API, named here so a break shows up as a compile error
rather than as a wrong answer:

- `GuestMemory::with_stack` and `GuestMemory::map_region` for the address space.
- `UnitBody { address, code }` and `TranslationUnit::new(&bodies, entry)` for a unit.
- `TranslatorBackend::translate_unit`, then `TranslatedBlock::code()`.
- `ExecutableCode::from_code` for the W^X seal.
- `GuestContext` and the block entry convention: guest `X0..=X5` in the System V argument
  registers, a context pointer as the seventh argument, guest `X0` back in `rax`.
- `STEP_BUDGET_FAULT` as the one fault code that means the budget ran out.
- `InterpreterBackend::translate_unit`, `TranslatedBlock::execution_plan()`,
  `ReferenceInterpreter::execute_with_state`.
- `TranslationError::UnsupportedInstruction { word, offset }` as the refusal.

## What Maabar deliberately does not do

- It does not decode ARM64. It compares four bytes at an offset to attribute a refusal to a
  symbol; that is matching, not decoding, and it is the only place bytes are looked at.
- It does not generate or manage executable memory. `ExecutableCode` is the engine's.
- It does not call `proxy-bridge`. That crate is the Android integration, one consumer of the
  engine, and it carries per-call allocation this emulator does not want.
- It publishes no ABI. No `cdylib`, no headers, no `#[no_mangle]` exports. The block entry
  convention belongs to the engine and is still moving; freezing a copy of it here would make
  the emulator a second source of truth for a convention it does not own.

## The one place the seam is thin

The engine reports a refusal as a word and a body-relative offset, with no body identity, so
the emulator matches the word back to its own bodies. That is unambiguous when the word is
unique and ambiguous when it is not, and `Refusal::is_ambiguous` says so rather than picking
one. `docs/ENGINE-FINDINGS.md` records the request that would remove it.
