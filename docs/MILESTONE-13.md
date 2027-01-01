# Milestone 13: execve, built as far as step 3

**Planned 29 December 2026. All five steps are in the tree and green.**

The decision is made (`docs/OPEN-QUESTIONS.md`): a guest may exec an AArch64 ELF under its own root,
anything outside is refused by name, the new image inherits the root and the working directory, and
the guest's `argv` and `envp` are what the new image sees. This document is the plan: steps 1 to 3
are built.

## Why it is not a small call

`run_image_watching` builds one `AddressSpace`, one code map, one `TranslationRuntime`, and one
`GuestContext` whose `memory` field borrows the address space mutably. The loop then enters the engine
again for every supervisor call it answers, carrying that context. Swapping the image mid-run means
the borrow has to be released between two entries, which means the state the loop carries across
entries - registers, `SP`, the step allowance, the flags, the thread pointer, the exception fields -
has to live outside the context and be copied in and out of it on every entry. Thirty-one places in
the loop touch the context today.

What made it smaller than it looked: the image does not have to be swapped inside the loop. When a
call asks for an exec, `run_one_image` returns, and its address space, its code map and the
`GuestContext` that borrows them all go out of scope with it. The loop starts the next image with a
fresh context and a process that was never rebuilt. The borrow problem above belongs to the plan of
swapping images under one running loop; ending the image's run first sidesteps it, which is why step 1
is a function boundary and not a copy of the loop's state in and out of the context.

## The steps, in the order I would take them

1. **Extract the body into `run_once`.** Done, as `run_one_image` with
   `Process::reset_for_image`, and the golden record and every test unchanged by it. Same parameters, plus `&mut Process`, and a
   `Process::reset_for_image(image_end, mapping_top)` that keeps the descriptors, the root, the
   working directory and the collected output, and resets the heap and the mapping top to the new
   image's. A pure refactor: every existing test and the golden record must stay green, and that is
   what says it changed nothing.
2. **An outer loop over images.** Done. `run_image_watching` becomes: build the process, then loop calling
   `run_once`, and when it comes back with an exec request, parse the new image and go round again.
   The counters (steps, translations, entries, syscalls, the syscall log) accumulate across images,
   because a person reading a run wants the whole of it.
3. **`Answer::Exec`.** Done, with the four errnos in place of a stop. `execve` reads `argv` and `envp` out of guest memory (an array of pointers,
   NUL-terminated), resolves the path under the root with the same `resolve` the file model uses,
   checks the first four bytes for `\x7fELF` and `e_machine` for AArch64, and answers with the path
   and the two vectors. `EACCES` for a path outside the root, `ENOEXEC` for something that is not an
   AArch64 ELF, `ENOENT` for a path that is not there.
4. **The entry block for the new image.** Done: `build_entry_block` takes the guest's vectors and lays them out the way a kernel does, and `AddressSpace::from_image_with_arguments` is the constructor that carries them. `build_entry_block` writes `argc = 1` and `argv[0] =
   "maabar"` today. It needs a variant that takes the guest's own `argv` and `envp` and lays them out
   above the new stack the way a kernel does.
5. **`O_CLOEXEC`.** Done: `openat`, `pipe2` and `dup3` mark a descriptor opened with it, `fcntl(F_GETFD)`/`F_SETFD` report and set it, and a successful exec closes every marked descriptor before the new image starts. A refused exec closes nothing. It is accepted and ignored today because nothing was inherited across an exec.
   Now something is, so a descriptor opened with it has to close, and a test has to say so.

## What would make this the wrong plan

If the engine ever grows the ability to run more than one image in one address space, steps 1 and 2
disappear. Nothing suggests it will: the engine is a translator with a code cache, and a new image is
a new code map.

## What is not in question

The policy. Root, relative path resolution, the guest's own `argv` and `envp`, `O_CLOEXEC` honoured -
that is a chroot's behaviour, and the questions it leaves (`EACCES` against `ENOEXEC`, whether a
refused exec stops the run or returns) are answerable from the file model's own precedent: an errno a
guest can act on for a path that is its own to name, and a stop that names the call for anything this
emulator cannot do at all.
