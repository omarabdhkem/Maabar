# Milestone 13: execve, planned and not built

**Planned 29 December 2026. No code for it is in the tree.**

The decision is made (`docs/OPEN-QUESTIONS.md`): a guest may exec an AArch64 ELF under its own root,
anything outside is refused by name, the new image inherits the root and the working directory, and
the guest's `argv` and `envp` are what the new image sees. This document is the plan, and the reason
it is a plan rather than a commit: the run loop owns one image, and the borrow of the guest memory
sits inside it.

## Why it is not a small call

`run_image_watching` builds one `AddressSpace`, one code map, one `TranslationRuntime`, and one
`GuestContext` whose `memory` field borrows the address space mutably. The loop then enters the engine
again for every supervisor call it answers, carrying that context. Swapping the image mid-run means
the borrow has to be released between two entries, which means the state the loop carries across
entries - registers, `SP`, the step allowance, the flags, the thread pointer, the exception fields -
has to live outside the context and be copied in and out of it on every entry. Thirty-one places in
the loop touch the context today.

## The steps, in the order I would take them

1. **Extract the body into `run_once`.** Same parameters, plus `&mut Process`, and a
   `Process::reset_for_image(image_end, mapping_top)` that keeps the descriptors, the root, the
   working directory and the collected output, and resets the heap and the mapping top to the new
   image's. A pure refactor: every existing test and the golden record must stay green, and that is
   what says it changed nothing.
2. **An outer loop over images.** `run_image_watching` becomes: build the process, then loop calling
   `run_once`, and when it comes back with an exec request, parse the new image and go round again.
   The counters (steps, translations, entries, syscalls, the syscall log) accumulate across images,
   because a person reading a run wants the whole of it.
3. **`Answer::Exec`.** `execve` reads `argv` and `envp` out of guest memory (an array of pointers,
   NUL-terminated), resolves the path under the root with the same `resolve` the file model uses,
   checks the first four bytes for `\x7fELF` and `e_machine` for AArch64, and answers with the path
   and the two vectors. `EACCES` for a path outside the root, `ENOEXEC` for something that is not an
   AArch64 ELF, `ENOENT` for a path that is not there.
4. **The entry block for the new image.** `build_entry_block` writes `argc = 1` and `argv[0] =
   "maabar"` today. It needs a variant that takes the guest's own `argv` and `envp` and lays them out
   above the new stack the way a kernel does.
5. **`O_CLOEXEC`.** It is accepted and ignored today because nothing was inherited across an exec.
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
