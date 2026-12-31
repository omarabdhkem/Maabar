# The chain model

Written before changing the dispatcher, because the change is a change to this
model and the model was never written down.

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

## Where busybox ends, and why it is wrong

From `MAABAR_DISCOVERY_DEBUG=1` on the pinned image:

```
entry 20 at 0x44a7cc (syscalls 18, x0 0x3, x30 0x4ba534)
call-target refusal: InvalidBranchTarget { target: 0x55f8e4 }, entry_point 0x44a7cc, x30 0x4048b8, x0 0x1
entry 21 at 0x55f8e4 (syscalls 18, x0 0x1, x30 0x4048b8)
ended lr=0x4048b8 reason=returned
```

The guest's atexit loop calls a handler through `blr x0` at `0x4048b4`; the
target `0x55f8e4` has no body, so the engine refuses it and the emulator
discovers a body there and resumes it - entry 21 - with the guest's `X30` still
pointing at `0x4048b8`, the instruction after the call.

The handler returns, and the chain ends **cleanly**. That is the defect: a
return to `0x4048b8` is a return into the middle of the caller's body, and
ending (3) is what should have happened - the engine's own rule is that a chain
may enter only an address the map names as a body.

The open question, and it is one question: why the return from entry 21 came
back as `outcome.next == 0` rather than as a `NoBodyAtAddress` refusal. Either
the guest's `X30` was zero inside the engine by the time the handler's `ret`
ran - which would mean a `call` was made between the refusal and the resume -
or `body_at(0x4048b8)` answers with the region that starts at `0x4048b0` and the
unit ended for another reason. The two have different fixes, so this gets
answered before either is made.

## The invariant the fix has to establish

**A chain may end cleanly only when its root returns to zero.** Every other
ending is a fault or a refusal that names an address.

If that invariant holds, then a discovered callee whose return address has no
body cannot silently finish the run: it refuses at the return address, which is
the same shape as any other branch to an address with no body, and the fix
becomes a map question - does every post-call instruction need to be a body
start? - rather than a dispatcher question.

## What the fix must decide

1. Whether the map must carry a body at every instruction a call can return to,
   including after an indirect call whose target was discovered. If it must, the
   change is in body discovery and the dispatcher is left alone.
2. Or whether the dispatcher should enter a discovered callee with `call` and,
   on a clean return, resume the caller at the guest's `X30`. That keeps the map
   as it is, and it makes the emulator responsible for a return the engine
   cannot express.

The first is a map that says what the program can do; the second is a
dispatcher that reconstructs a call frame the engine never had. The model above
says the first is the honest one, and the second is a workaround for a map that
is missing an entry.
