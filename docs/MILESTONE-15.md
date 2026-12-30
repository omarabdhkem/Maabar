# Milestone 15: directories that behave like directories, planned

**Planned 30 December 2026. Step 1 is built; steps 2 to 4 are not.**

## Read this first: the listing is live, and nothing follows a link

Two limits shape everything below, and both are choices this repository already made.

A directory is read from the host every time it is read: `getdents64` re-reads the directory, sorts
the names, and continues after the last one it handed out. A file that appeared since the open is in
the listing and one that went away is not. That is deliberate - the snapshot was a divergence with a
test, and the test was deleted on purpose when the listing became live - and it has a price this
milestone has to pay rather than hide: a position in the listing is a position in the listing *as it
is now*, not a cookie that still means the same thing after the directory changed.

Nothing in the file model follows a symlink. A path whose last component is a link is refused, and so
is one whose parent resolves through a link to somewhere outside the root. A kernel follows links and
then checks where they led; this emulator refuses instead, so a program that walks a tree containing a
link stops with `EACCES` rather than walking somewhere it should not. Widening that is a separate
decision and is not in this milestone.

## What is already there

`O_DIRECTORY` opens a listing, `getdents64` reads it, `chdir` sets the working directory, and
`mkdirat`, `unlinkat` and `renameat` change it. `guest/dir_walk.rs` walks a listing to its end (163
steps, 10 calls), `guest/list_after_write.rs` lists after creating a file, and
`guest/relative_paths.rs` opens paths relative to the working directory (86 steps, 12 calls).

## The two questions, decided here rather than in the code

**What a directory stream is.** In a kernel it is an open file description whose position is a byte
offset into the directory's own storage. There is no such storage here: the listing is the host's,
sorted by name. So the position becomes **a byte offset into the sorted listing as it is now**,
computed the way `d_off` already is - the offset of the next record - and a seek means "start at the
first record whose offset is at or after this one". Zero is an exact rewind. A position taken before
the directory changed may land on a different entry; that is what a live listing costs, and it is
written down here so nobody has to discover it.

**Where a relative `chdir` resolves.** Against the process's own working directory, because that is
what a kernel does and what the process carries across an `exec`. `..` steps up and stops at the root,
and a link in any component is refused. Both are the file model's existing rules; this milestone's job
is to test them where they bite, which is not where the existing fixtures look: `chdir("..")` from a
subdirectory and then a relative open, `chdir` of a file, `chdir` out of the root, and `getcwd` after
each.

## The steps, in the order I would take them

1. **A position a guest can use.** Done. `OpenDir` keeps a byte offset rather than the last name it handed
   out, `getdents64` starts at the first record at or after it and reports the next record's offset in
   `d_off`, and `lseek` on a directory answers and sets the position instead of `ESPIPE`. A pure
   addition to what works: every existing test and the golden record must stay green.
2. **The listing a kernel gives.** Done. `.` and `..` come first, sorted among themselves, and every
   record carries its own `d_type` - directory, regular file, fifo, character device, block device,
   link, socket - rather than `DT_UNKNOWN`. `..` at the root carries the root's own inode, so a guest
   that walks up cannot name the host's parent. `guest/dir_walk.rs`'s expectation changed with it,
   which is the point of the step: the test is what says the listing is a listing.
3. **`chdir` where it bites.** Done. Up and down with a relative open after each, a file (`ENOTDIR`),
   a path out of the root (`EACCES`), and `getcwd` after each.
4. **The edges, named.** Partly done. A directory removed while a descriptor is open on it reads as an
   empty listing, which is the host's own answer to that rather than an invented one. A listing that
   grows between two calls was already a test - `a_listing_is_live_so_a_file_created_after_the_open_appears`,
   and `guest/list_after_write.rs` behind it. Not built, and therefore not claimed: a test that the
   32-bit `getdents` is refused by name (it is absent from the table, so it is refused as an unknown
   call, but nothing names it), and what `d_off` means after the directory changed under a saved
   position. Both are written here rather than implied by the absence of a failure.

## What would make this the wrong plan

If the engine grew a filesystem layer that owned directory handles, step 1 would belong there rather
than here. Nothing suggests it will: the engine translates instructions and knows nothing about files.
