# Maabar

**An AArch64 user-mode emulator, built on the [Barzek](https://github.com/omarabdhkem/Barzek) translation engine.**

*Named after معبر, the crossing: the place where one machine's code passes into another's.*

Maabar hands an AArch64 program to a machine that is not AArch64 and runs it. No ROM, no
system image, no vendor UI: you give it an AArch64 ELF and it loads it, builds an address
space, and executes it through Barzek, which translates the code to x86_64.

Maabar and Barzek are separate projects, and this is deliberate. Barzek is a translation
engine: a decoder, a lowerer, a code cache, W^X executable memory and a reference
interpreter. It has no idea what a program is. Maabar is the machine around it.

| Maabar owns | Barzek owns |
| --- | --- |
| the guest ELF loader and address space | decode |
| the execution loop | lowering to x86_64 |
| guest state at every boundary | the code cache |
| syscall semantics | executable memory |
| the device and file model | the interpreter fallback |
| threading | the refusal vocabulary |

Nothing in Maabar calls `proxy-bridge`, Barzek's Android `NativeBridgeItf` integration. That
integration is one consumer of the engine; this is another, and it shares no code with it.

Maabar publishes no ABI. It is a Rust library and a Rust binary, with no `cdylib`, no C
headers and no exported C symbols, because the engine's block entry convention is still
moving and nothing here should freeze it.

## Status

Milestone 1 only: the seam, proved in both directions.

- A freestanding AArch64 ELF, built with `-nostdlib`, whose entry calls a second function,
  is loaded by Maabar's own loader, translated by Barzek, and returns the value the host
  computes for the same arithmetic.
- A function Barzek refuses is caught, reported with its symbol, its offending word and its
  offset, handed to the interpreter backend, and still returns the correct value.

There are no syscalls, no threads, no signals and no real address space yet. A program that
needs any of those does not run.

`docs/MILESTONE-1.md` has the two halves with their numbers, `docs/SEAM.md` has the split,
and `docs/ENGINE-FINDINGS.md` records what building against the engine turned up.

## The engine commit this is built against

Barzek at `b150ae1bd498872addfcf23082e54d020714deaa`, as a git dependency on the
`translation-core` crate. Every number in these documents was measured at that commit, and
the pin moves only by an explicit edit. Cross-function calls are being rebuilt on the engine
side, so the commit matters more than the version number.

## Quick start

You need an x86_64 Linux host and Rust 1.90 or newer.

```sh
git clone https://github.com/omarabdhkem/Maabar
cd Maabar
cargo build --workspace
./scripts/build-guest.sh          # the two AArch64 test images
./target/debug/maabar guest/bin/sum_bl.elf
```

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
backend translator, 1304 bytes of x86_64, fault None
x0 = 55
```

The second fixture is the refusal:

```sh
./target/debug/maabar guest/bin/sum_blr.elf --arg 0 --arg 0 --arg-symbol accumulate
```

```text
entry _start at 0x210180, unit of 2 bodies: _start, accumulate
refused: _start refused word 0xd63f0040 at +16 (guest 0x210190)
backend interpreter
x0 = 55
```

`--arg-symbol accumulate` is the loader doing its job: the name is resolved against the
image's own symbol table and the address arrives in X2, so the guest can call through a
register. The translator cannot lower `blr`, because a register target is not a static
branch, so the run falls to the interpreter and still returns 55.

## Licence

Apache-2.0.
