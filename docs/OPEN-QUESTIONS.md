# Questions for the owner

Each of these is a decision this repository should not make by default. They are written so they can
be answered in a line, and nothing is built toward an answer while they are open.

## 1. Sockets: refused, and that is the answer for now

**Answered by default on 29 December 2026: refused.** The question back was "what are they even for",
and the honest answer is that nothing this emulator is being built to run needs them yet. A refusal
that names itself is an honest sandbox; a network a guest can reach is a decision with consequences
nobody has asked for. `socket`, `bind`, `listen`, `accept`, `connect`, `sendto` and `recvfrom` stay
refused by name, and this is revisited when a program he wants to run actually needs one - not before.

The rest of this section is kept as the question it was, because it is the shape the answer will take
when it comes back.

## 1a. Sockets: what a guest may reach

The file model has a root, and the root is the answer to "which host paths may a guest see". A socket
has no such answer, and the two obvious ones are very different:

- **A host passthrough**: the guest's `socket`/`connect`/`send`/`recv` become the host's, so a program
  under the emulator can reach whatever the host can. Simple, useful for testing real clients, and it
  gives a guest the machine's network identity and its access.
- **Nothing, refused by name**: `socket` and the family stay refused, and a program that needs a
  socket does not run here. Safe, and it is where the emulator is today.

The questions that settle it:

1. May a guest open an outbound connection at all?
2. If yes, to which addresses and ports - anything the host can reach, or a list?
3. If a connection is refused, is that `EACCES`, `ECONNREFUSED`, or a refusal by number that stops the
   run and says which call it was?

The third one matters more than it looks: the first two are policy, and the third decides whether a
refused program fails in a way a person can read or in a way that looks like its own bug.

Until this is answered, `socket`, `bind`, `listen`, `accept`, `connect`, `sendto` and `recvfrom` are
refused by name, and nothing in the tree is written to make the answer easier to implement later.

## 2. execve: answered conservatively on 29 December 2026, and built the same day

**The decision: a guest may exec an AArch64 ELF that lives under its own root.** Anything outside the
root is refused by name. The new image inherits the root and the working directory, and the `argv` and
`envp` the guest passes are what the new image sees. That is what a chroot does, it is the smallest
thing that makes a program able to run a program, and it is the version that cannot surprise anyone.
It is written down as conservative rather than settled: if he wants something wider later, widening a
rule that is written down is easy and narrowing one that was assumed is not.

What the code answers, since steps 1 to 3 of `docs/MILESTONE-13.md` are in: a refused `exec` returns
to the guest with `EACCES` for a path that leaves the root, `ENOENT` for a path that is not there,
`ENOEXEC` for a file that is not an AArch64 ELF, and `EFAULT` for a pointer the guest does not have,
so the program fails in a way it can act on rather than in a way that looks like its own bug.

What was open, and is closed: descriptors marked `O_CLOEXEC` did not close. They do now - `openat`,
`pipe2` and `dup3` mark them, `fcntl(F_GETFD)` and `F_SETFD` report and set the flag, and a successful
exec closes every marked descriptor before the new image starts, while a refused exec closes nothing.

The rest of this section is the question as it was asked.

## 2a. execve: what a guest may run

`execve` is refused by name today. A program that runs a program is the next thing a user-mode
emulator is asked for after files and pipes, and it is a decision for the same reason sockets are: the
answer decides what the host's disk and process table are exposed to.

The questions that settle it:

1. May a guest `exec` at all?
2. If yes, what may it exec - any path under its root that is an AArch64 ELF, or a list?
3. Does the new image inherit the root and the working directory, or start again at the root?
4. What does the guest see when an `exec` is refused: `EACCES`, `ENOEXEC`, or a refusal by number that
   stops the run and names the call?

The fourth is the same question as the socket one, and it has the same answer: a refusal that stops
the run and says which call it was is a program that fails legibly, and an errno a guest acts on is a
program that fails in a way that looks like its own bug.

This is answered above, and `execve` is no longer in the refusal list: the conservative version is
built, and `docs/MILESTONE-13.md` carries what is left of it.

## 3. The engine pin

`main` names one engine commit and the branch names another. Moving the pin is a change that makes
every number in this repository belong to a different engine, so it is not a decision to take in a
commit message. It is asked here rather than assumed.

## 4. fork and wait: answered on 29 December 2026

**The decision: a guest may fork, and wait goes with it.** The child gets a copy of the address space,
the descriptor table, the root and the working directory; the parent gets the child's pid and the child
gets 0; `wait` is part of the same decision, because a fork nobody waits for leaves a zombie and that is
not a state this emulator should be able to reach. It is written down as a plan rather than as code:
`docs/MILESTONE-14.md` carries the steps, the copy-not-copy-on-write choice and the descriptor
question.

**Signals are not part of it, and stay as they are:** `rt_sigaction`, `rt_sigprocmask` and
`sigaltstack` are accepted and do nothing, `kill` and `tgkill` stay refused by name, and a write to a
pipe nobody reads answers `EPIPE` rather than raising `SIGPIPE`. That is a documented limit rather than
a decision nobody has made.

The rest of this section is kept as the question it was, because it is the shape the answer took.

The questions that settle it, each answerable in a line:

1. **May a guest fork at all?** A second process is a second address space, a second descriptor table
   and a second working directory, and the run loop that runs one image at a time has nowhere to put
   it. If the answer is no, `clone` stays refused by name and the question below closes with it.
2. **If yes, what does a child inherit?** The same root, the same open descriptors (shared offsets or
   copies?), the same working directory, the same image. The root is the one that matters: a child that
   can name a path its parent could not would be a hole in the file model rather than a new process.
3. **Is `wait` in scope before `fork`?** They are one decision in practice. `wait` without `fork` has
   nothing to wait for and would answer `ECHILD` for ever; `fork` without `wait` leaves a child whose
   exit nobody reads and an emulator that cannot say when a run is over.
4. **What does a guest see when these are refused?** The same question as for `execve`, and it deserves
   the same answer rather than an assumed one: an errno the guest can act on (`EAGAIN` for `fork`,
   `ECHILD` for `wait`), or a stop that names the call. The first is a program that fails in a way that
   looks like its own bug; the second is a program that fails legibly.
5. **Are signals in scope at all?** Today nothing delivers one: `write` to a pipe nobody reads answers
   `EPIPE` instead of raising `SIGPIPE`, and `kill` is refused. If signals arrive, they arrive with a
   decision about who may send one to whom - a guest killing its host's processes is the same class of
   question as a guest reaching the host's network.

The third and the fifth are the ones that decide how big this is. A fork that nobody waits for and a
signal that nothing delivers are both halves of a process model, and half of one is worse than none.

## The two-register `LD1` busybox's `memset` uses: engine work or an honest refusal?

Busybox stops at `0x403030` on `ld1 {v1.16b, v2.16b}, [x1]`, inside its NEON `memset`. The
engine at `maabar-pin-4` decodes only the one-register form of that class; busybox's text
carries 24 one-register words and 8 two-register ones. The measurement and the encoding are
in `docs/MILESTONE-18.md`.

Two ways forward, and the choice is not Maabar's alone:

- **Extend the engine** with the two-register variant and cut a `maabar-pin-5`. This is the
  only path that gets the applet list printed, because every buffer busybox zeroes goes
  through this routine.
- **Refuse it by name** and stay blocked there. The refusal already says the word and the
  offset; what it cannot say is the instruction, because naming it is the same decoder work.

