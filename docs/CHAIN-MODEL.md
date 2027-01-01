# The chain model

Written before the dispatcher changed, because the change was a change to this
model and the model had never been written down; updated afterwards to record
what the change turned out to be.

## What a chain is

A **chain** is one call into the engine: a root address, and every body the
engine dispatches from it without handing control back to the emulator. The
engine's `run_chain` loops over bodies, following each unit's `outcome.next`
until something ends it.

A chain ends in exactly three ways:

1. **A clean return**: a unit's `outcome.next` is 0. The engine returns `Ok`, and
   this is the only ending that means "the program finished what it was doing".
2. **A fault**: the unit set a fault code (a supervisor call, a memory fault, a
   step budget). The engine returns `Err`, with the state the fault left.
3. **A refusal**: the next address is not one the code map names as a body. The
   engine returns `Err(CallTarget)`, and the refusal says which of the two cases
   it is - outside every region, or inside a region where no body starts.

## Who owns the root

`call(target)` makes `target` a **root**: it saves the host's `X30`, sets the
guest's `X30` to 0, runs the chain, and restores the host's `X30` if the chain
returned cleanly. Zeroing `X30` is what makes ending (1) mean "the root
returned": a `ret` inside the chain goes to 0 and the chain is over.

`resume(target)` **continues** a chain. It keeps the guest's `X30`, so a `ret`
inside it goes back to the guest's caller rather than to 0.

So the root is owned by whoever called `call`. Everything after it is a
continuation of that root.

## What the emulator does with that

- The first entry of a run is `call(entry_point)`: the process's own root.
- Every later entry is `resume`. There are two kinds:
  - **after a supervisor call**, resumed at the instruction after the `svc`;
  - **after a discovery**, resumed at a call or branch target the map did not
    hold, once a body for it has been found and added.

## Where busybox ended, and what it was

From `MAABAR_DISCOVERY_DEBUG=1` and the engine's chain trace on the pinned
image, at engine `6211db0`:

```
chain: 0x4048b8 -> next 0x4048c0 (pc 0x4048b8, x19 0x0)
call-target refusal: InvalidBranchTarget { target: 0x55f8e4 }, entry_point 0x44a7cc, x30 0x4048b8
entry 21 at 0x55f8e4 (x30 0x4048b8)
chain: 0x55f8e4 -> next 0x4048b8
chain: 0x4048b8 -> next 0x0
```

The atexit loop at `0x4048a0` finishes with `X19` at zero and falls through to
its epilogue at `0x4048c0`, which restores `X29` and `X30` and tail-calls the
stub at `0x55f8e4` with `b`. The stub is real code - `nop; stp; mov; ldp; ret` -
but no symbol covers it, so the map holds no body there.

The dispatch to `0x4048c0` was correct and the map held it; what failed was the
translation of the unit at `0x4048c0`, because a unit was refused outright when
any branch in it named an address the map did not hold. So the epilogue never
ran, `X30` was never restored, and the value left in it was the `blr`'s own
return address `0x4048b8`. The emulator discovered the stub, resumed it with
that stale state, the stub returned to `0x4048b8`, the finished loop re-entered
with `X19` at zero, wrapped its counter, and eventually branched through a
register holding zero - which the chain reported as a clean end.

The lesson generalizes: a function is not untranslatable because of where one of
its tail branches happens to point. The address belongs to the dispatcher, which
names it with the guest state that existed when the branch ran.

## The invariant

**A chain may end cleanly only when its root returns to zero.** Every other
ending is a fault or a refusal that names an address.

**And a branch out of every body a unit carries is the dispatcher's question,
not the translator's.** The dispatcher is the only place that can answer an
address the map does not hold: it names it, with the state the guest had, and
the run's discovery is what moves past it. A branch that stays inside a carried
body is still refused at translation time unless it names an instruction the
unit emits.

The two together are what closed the exit path: the epilogue is translated, it
restores `X30`, the stub is discovered and entered with the state the program
really had, and the run reaches `exit_group` and ends with `exit 0`.

## A padding note

A body that begins with a `nop` before its prologue is a padding convention, not
an instruction the function needs. A body finder that starts a unit at the `nop`
produces a unit that runs one instruction and falls into the real prologue. That
is harmless - the `nop` retires and the prologue runs - but it is worth knowing
when a body count moves for no visible reason: the count follows the padding,
not the code.
