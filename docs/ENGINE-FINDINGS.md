# What building against the engine turned up

**Measured at Barzek `b150ae1`, 26 December 2026, while building milestone 1.**

Three findings, in the order they cost time. Each is a fact about the engine as it is today,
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

The emulator has not hit this yet because both fixtures are two adjacent functions. It will
hit it on the first real ELF, so it is recorded here before that happens rather than after.
