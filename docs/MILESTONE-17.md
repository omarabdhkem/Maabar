# Milestone 17: a run with more than one process running, planned

## The program this milestone exists for

A parent forks a child, the two are joined by a pipe, and together they move more than one pipe's
worth of bytes: the child writes 128 KiB, the parent reads it and checks the count. It is the shape of
`cat big.txt | wc -c`, which is the shape of most of what a shell does.

**It fails today, and the reason is structural rather than a missing call.** `fork` runs the child to
its exit inside the syscall handler before the parent continues (`crates/maabar-core/src/exec.rs`,
around line 810-885). The pipe holds `PIPE_CAPACITY` = 64 KiB (`syscall.rs:279`), so the child's write
of 128 KiB fills it and then answers `EAGAIN` - and the only process that could drain it is the parent,
which is not running and cannot run until the child has finished. A guest that retries a bounded number
of times exits with a short count; one that retries for ever hangs the run. Either way the byte count
is wrong, and no amount of work in the guest fixes it: the engine has exactly one process in flight.

After the milestone the same program completes with 131072 bytes read and both processes exiting 0.

**The fixture fails, it does not hang.** Both processes waiting on a pipe neither can fill is a
deadlock, and a deadlock in a test binary stops the run rather than failing it - the same defect the
leak test was rewritten to avoid. So the parent's read loop has a maximum number of `EAGAIN` answers
and reports, when it gives up, how many turns each process had. Today's red run is therefore a printed
"the child never ran" with a turn count, not a killed process, and the same bound is what makes the
test safe to leave un-ignored later.

**Why the acceptance test is a guest program we write and not `sh`.** The engine does not yet run a
real Linux binary: there is no dynamic loader, no libc, and every image in `guest/` is hand-written
assembly or a `no_std` Rust fixture. So the honest statement is that the program which fails today is
a guest that does what `cat big | wc -c` does, and the day the engine runs a real `sh` this fixture is
the test that says the pipeline works. Saying "curl" or "a proxy" instead would be a claim about
programs the tree cannot load yet.

## Read this first: what a scheduler here is not

**Not preemptive.** Nothing switches because time passed. A guest runs until it asks the engine for
something, and the engine may switch at that point. No timers, no signals delivered, no host threads:
a run stays a function of its input, and the same image produces the same syscall log twice in a row.
Every test in this tree compares a run against an expected trace, and a scheduler that switches on a
clock makes those traces a lottery.

The cost, said plainly: a guest that never calls into the engine - an infinite loop of arithmetic -
runs until `MAX_EXECUTION_STEPS` and no other process gets a turn. That is a limit of this milestone,
not a bug to be found in it.

**`EAGAIN` stays.** A socket read with no data still answers `EAGAIN` rather than parking the process
until data arrives. Parking is the natural follow-on, but it needs a readiness wait that belongs to the
scheduler, and it is worth doing only once switching exists and is proven.

**One address space at a time.** A process's memory is an `AddressSpace` and the translation cache is
keyed to it, so switching swaps the space rather than running two at once.

## What is already there

`run_loop` threads one process's execution state as twenty parameters: image and bodies, entry point
and arguments, `AddressSpace`, `syscall::Process`, `TranslationRuntime`, registers, `sp`, `flags`,
thread pointer. `fork` builds a second copy of most of them in its own handler
(`process.forked()`, `space.duplicate()`), runs it to its end, then records the child and its status.

`syscall::Process` already holds what belongs to a process rather than to a moment: descriptors, io,
inaccessible pages, the objects behind the descriptors (`Rc<RefCell<Objects>>`, shared with a child),
root and working directory, heap, mapping top, signal mask, children, refusals.

So the split is half done: the durable state is in `Process`, the running state is a list of locals.

## The two questions, decided here rather than in the code

**When may the engine switch?** Only where the guest asked the engine for something and the answer
would have been "wait": a call that answered `EAGAIN`, and `wait4` for a child that has not exited. Not
on every syscall - switching on every call makes the interleaving depend on how many calls each
process makes, which is deterministic but arbitrary and impossible to explain in a fixture.

**Who chooses what runs next?** The scheduler, round-robin in fork order. No `sched_yield` in this
milestone, because a yield call is a promise about fairness the engine does not make. A process that
answered `EAGAIN` goes to the back of the queue and is not retried until every other runnable process
has had a turn - otherwise one guest spinning on a full pipe starves the one that would drain it.

## The steps, in the order I would take them

1. **The limit, written down and made testable - and this is the stopping point.** `docs/STATE.md`
   says in words what is true today: one process runs at a time, `fork` runs the child to its exit, and
   a pipe or socket that needs both ends to move fails. Beside it goes the acceptance test above,
   committed `#[ignore]`d with the reason naming this milestone, so the tree carries the program that
   would prove the limit gone rather than a paragraph claiming it. A milestone abandoned after this
   step leaves the tree strictly better: the assumption is explicit, the counter-example exists, and
   nothing that was green moved. A census line counts the ignored test, so it cannot disappear quietly.
2. **The context struct, as a refactor with no behaviour change.** `run_loop`'s twenty parameters
   become a `Running` (image, bodies, entry point, arguments, space, runtime, registers, sp, flags,
   thread pointer) plus the process it runs on. Same numbers before and after; the diff is a rename and
   a struct, for the same reason the `Permissions` struct got its own commit.
3. **The queue, and the acceptance test turned on.** A `Run` holds the runnable and the parked
   contexts; `fork` puts the child on the queue and returns its pid without running it; the loop takes
   the next runnable context and runs it until it asks for something that would wait. Step 1's ignored
   test loses its `#[ignore]` in this commit and passes, and that diff - one attribute and a doc line -
   is the proof that the milestone did what it claimed. The fixture's own bound is what makes that
   commit safe: a scheduler that parks both processes and never wakes one fails the test with a turn
   count instead of hanging the suite.
4. **`wait4` parks the parent.** A parent that waits for a child that has not exited is parked until
   the child ends, then takes the status and is runnable again. `ECHILD` for a pid that is not its
   child stays exactly as it is.
5. **The refusal that is left.** A blocking read that parks the process is not in this milestone, and
   the refusal line says so by name, so a guest that wanted it gets a sentence rather than a hang.

## What this invalidates, and what we will not be able to compare across it

This is the section that decides whether the milestone is cheap or expensive, and it is why the parent
question ("name the program") matters more than the design.

**Tests whose subject is the assumption itself.** `crates/maabar-tests/tests/fork.rs` has five tests
and two of them are statements about one-process-at-a-time behaviour:
`a_child_writes_into_the_pipe_its_parent_reads` passes today only because the child finishes before
the parent resumes, and `the_child_s_own_calls_are_in_the_run_s_log` asserts the child's calls appear
in the run's log. Both must be re-measured, and the first one is a candidate to be *replaced* by the
acceptance test rather than kept: it passes for the wrong reason and it will keep passing for a
different wrong reason after the change.

**Fixtures that count retries.** `guest/tcp_echo.rs` retries its read up to 20000 times and
`guest/poll_then_read.rs` bounds its polls. Those bounds were chosen against a world where nothing else
runs; after switching they measure the scheduler as much as the socket. Their assertions stay, their
bounds may move, and the commit says which moved and why.

**Numbers that stop being comparable across the change.** Any per-run total that aggregates a child's
work into the parent's - `steps`, `syscalls`, `engine_entries` in the run report - and any test that
asserts on syscall-log ordering. Before the change a child's calls are one contiguous block; after it
they interleave. So the run report's totals for any image that forks are a *new* number, not a moved
one, and nothing measured before this milestone should be compared against anything after it for those
images. Tests that do not fork are unaffected and their numbers must not move at all - if one does,
that is a defect in the refactor and not a consequence of the feature.

**What gets re-run and reported.** Core lib (83 today), the files suite in two complementary halves
(9 + 5 today), the fork suite (5 today), and the census count. All at the head they are measured on,
with the fork-image totals marked as not comparable to the old ones.

## What would make this the wrong plan

If the only programs that need concurrency in this engine are the ones we write to prove it needs
concurrency, the machinery is paid for by every fixture and bought by nothing, and the honest move is
to keep one process at a time and write that limit into `docs/STATE.md` as a decision rather than a
gap. The acceptance program above is the test of that: it is the shape of a shell pipeline, and a shell
pipeline is the first thing anyone will try to run.

If a target needs preemption - a CPU-bound guest another process must interrupt - cooperative
switching at syscall boundaries does not serve it, and this milestone is the wrong first step rather
than an incomplete one. Nothing in the tree suggests that target yet, and preemption with a translation
cache is a change of a different size.
