# Milestone 14: fork and wait

**Planned 29 December 2026. All five steps are built.**

## Read this first: there is one thread

A child cannot run while its parent does. It runs when the parent waits for it, or after the parent
exits. That is the shape of almost every program that forks - fork, work, wait - but a program that
expects its child to make progress alongside it will behave differently here, and that difference is
the one thing in this milestone that a working program can trip over. It is the first thing in this
document on purpose.

The decision is made (`docs/OPEN-QUESTIONS.md`, section 4): a guest may fork. The child gets a copy of
the address space, the descriptor table, the root and the working directory; the parent gets the
child's pid and the child gets 0; `wait` goes with `fork`, because a fork nobody waits for leaves a
zombie and that is not a state this emulator should be able to reach. Signals stay as they are -
accepted and ignored - and are a documented limit rather than part of this.

## The two questions the plan settles

**Memory: a copy, not copy-on-write.** Each fork copies every mapped region - the image's segments, the
heap, the stack, the argument block, the anonymous mappings - into a fresh address space. It is honest
and simple and it can be measured: for the real image in `probe/` that is a few megabytes per fork,
which is nothing at this scale. Copy-on-write would be a claim about the address space this emulator
has not made yet, and the engine's memory is a list of regions rather than pages with a shared
reference count, so the claim would have to be built first.

**Descriptors: the table is copied and the objects are shared.** A kernel copies the descriptor table
and shares the *file descriptions* behind it, so a parent and child writing to one pipe write to one
pipe, and a read in the child moves the offset the parent sees. Copying the objects too would be
simpler by one refactor and wrong in the way that matters most: a pipe that does not connect is not a
fork a program can use. So the files, directories and pipes move behind `Rc<RefCell<..>>`, and a
descriptor is a tag into a table of shared objects. That is a mechanical change to the places that
read and write them, and it is its own step so it can be green on its own.

## The steps, in the order I would take them

Steps 1 to 3 name the commits that did them. Those commits are not in this history any more, so
the steps are recorded by what they did rather than by a hash that resolves nowhere.

1. **`AddressSpace::duplicate`.** Done. Every region's bytes copied into a new `GuestMemory`, the layout
   copied with it, and the stack's own bytes written over the fresh stack the engine allocates. A pure
   addition: every existing test and the golden record must stay green, and that is what says it
   changed nothing. The test: the copy reads the same bytes at the same addresses, and a write to one
   of them is not visible in the other.
2. **Objects that can be two.** Done. Files, directories and pipes behind `Rc<RefCell<..>>`, so a copied
   descriptor table points at the same objects. Still no new call: the proof is a unit test with two
   `Process` values made by `Process::forked()`, one pipe between them, a write through one and a read
   through the other, and a file offset that moves for both.
3. **`Answer::Fork`.** Done: first the extraction, and the commit after it. Its first move was an extraction, the same shape as execve's step 1: the loop
   body leaves `run_one_image` as `run_loop(image, bodies, entry, space, process, registers, runtime,
   ...)`, so a child's duplicated address space and forked process can be run by the same code with its
   own runtime over the same bodies. Nothing else changes in that move, and every test and the golden
   record must stay green through it. Then `clone` (220, which is also where `fork` lands in the asm-generic table) copies
   the address space, the descriptors, the root and the working directory, queues the child, and
   answers the parent with the child's pid while the child's own copy starts with 0. The run loop holds
   a process list now rather than one process. First runnable proof: a fixture that forks, the child
   exits 7, the parent exits 9, and the run reports 9 with the child's 7 reaped and visible.
4. **`wait4`.** Done: the status is in the guest's own word, the child is reaped, and a second wait answers `ECHILD`. The parent never blocks here, because its child has already run. The parent blocks, the child runs to its exit, and the status lands in the guest's own
   buffer; a child that has already exited waits as a zombie until it is reaped; a wait with no
   children answers `ECHILD` and does not stop the run. The run ends when the last process has exited,
   and the report says which one it was.
5. **The edges, named.** Done, as limits rather than code: `kill` and `tgkill` stay refused by name, signals stay accepted and ignored, a child that faults stops the run rather than reporting a signal status, and a grandchild is not in the report. A child that faults; a parent that exits before its child; a `fork` that
   cannot allocate; `kill` and `tgkill` still refused by name; and the divergence test for anything
   this model does not do that a kernel does.

## What would make this the wrong plan

If the engine grows threads, step 1's copy becomes a decision about sharing pages rather than a
decision about regions, and step 3's single-threaded scheduling stops being the model. Nothing suggests
it will: the engine is a translator with a code cache and no scheduler.

## What is not in question

The scope above is the owner's: a copy of the address space, the descriptor table, the root and the
working directory, the pid to the parent and zero to the child, and `wait` with it. Signals stay
accepted and ignored until they are asked about separately.
