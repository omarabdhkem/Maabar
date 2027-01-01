# Milestone 11: the file model

**Built and measured 29 December 2026, engine `ab148b0`, Rust 1.101.0, x86_64 Linux.**

The image runs to its own exit and prints. What it could not do was touch a file: `openat` served
`/dev/null` and refused every other path by number, `read` was end of file on everything, and there
was no path namespace at all. This milestone gives the guest a directory and makes the descriptor
table carry real files.

## What the guest gets

`--root DIR` on the command line, or `run_image_with_root` in the library. A guest path resolves
under that directory:

- `openat(AT_FDCWD, path, flags, mode)` opens the host file, for `O_RDONLY`, `O_WRONLY` or `O_RDWR`,
  with `O_CREAT`, `O_TRUNC` and `O_APPEND`. `O_CLOEXEC` and `O_NOFOLLOW` are accepted and are
  no-ops, because nothing is inherited and nothing is followed.
- `read`, `write`, `writev`, `lseek` and `fstat` act on the file behind the descriptor. The offset
  is the guest's, kept in the descriptor's own entry; `fstat` reports `S_IFREG` and the host file's
  size.
- `close` drops the host handle, so a descriptor that was closed and reopened does not hold two.
- `ppoll` reports a regular file as always ready, which is what a kernel reports for one.

## Directories

`openat` with `O_DIRECTORY` gives a descriptor on a listing, and `getdents64` reads it a buffer at a
time: `d_ino`, `d_off`, `d_reclen`, `d_type` and the name with its NUL, padded to eight bytes. A
buffer too small for the next record ends the call rather than splitting a record, which is what a
kernel does and why a guest can read a directory with any buffer at all. `read` on a directory is
`EISDIR`, as a kernel answers it. `mkdirat` creates a directory under the root, and `newfstatat`
reports a real path - `S_IFREG` or `S_IFDIR` and its size - where it used to answer `ENOENT` for
everything.

Two things this does not do, said plainly:

- **The listing is live, at the cost of a host call per read.** Every `getdents64` reads the
  directory again and starts after the last name this descriptor handed out, so a file created after
  the open appears and one removed stops appearing. The position is a name rather than an index, so
  an entry coming or going does not make the guest skip one.
- **Entries are sorted by name.** A host's own order is a fact about its hash table and would make a
  recorded run unrepeatable for a reason that has nothing to do with the guest.

`guest/list_after_write.rs` is the fixture for the live listing, and the only one that asks for that
order: open `.` with `O_DIRECTORY`, *then* create `made.txt`, *then* read the listing. A snapshot
taken at the open would not have the new name. The test runs it twice over the same root, so the
second run finds the file already there and `O_CREAT` without `O_TRUNC` has to open it rather than
fail.

`guest/relative_paths.rs` is the one that pins `..`: mkdir `/a` and `/a/b`, chdir into `/a/b`,
create `../data.txt` (which is `/a/data.txt`), write to it, chdir to `/`, read `a/data.txt` and print
it, then ask for `../data.txt` from the root and check that it does *not* open the file under `/a` -
86 steps, 12 calls, exit 0, three bytes out, and the host tree afterwards is `/a/b` and `/a/data.txt`.

`guest/dir_walk.rs` opens `/` with `O_DIRECTORY` and prints every name it finds, reading each one at
the offset its own record says: 163 steps, 10 calls, exit 0, sixteen bytes out for a directory of two
files and one subdirectory. The fixture parses the record itself, so a wrong offset in this
emulator's record prints garbage rather than passing.

## Making a mess and cleaning it up

`mkdirat`, `unlinkat` (with `AT_REMOVEDIR` for `rmdir`), `renameat` and `chdir`, and `getcwd` reports
where the guest actually is. A relative path starts at the working directory, and `..` is resolved
the way a chroot resolves it: one component up, and nothing above the root to step to.
Both paths of a rename resolve under the root, so a rename cannot move something out of it.

`guest/file_lifecycle.rs` runs the whole sequence - mkdir, chdir, getcwd, create with a relative
path, write, close, rename, reopen, read the byte back, unlink, chdir to the root, rmdir - and exits
with the number of the first step that did not work: 106 steps, 13 calls, exit 0, and the root empty
of everything it made afterwards.

## The listing was a divergence, and the test that named it was deleted on purpose

The listing used to be a snapshot taken when the directory was opened, so a program that created a
file and then listed the directory it was in got a wrong answer that looked fine. That was recorded as
a divergence with a test that asserted it - `a_listing_is_a_snapshot_taken_when_the_directory_was_opened`
- so that making it live would break something on purpose rather than be discovered later.

This is that break. The test is gone and `a_listing_is_live_so_a_file_created_after_the_open_appears`
stands in its place, asserting the behaviour a program expects instead of the behaviour that was
cheap. The old name is written here so the deletion is a record and not a silence.

## What is refused, and why it is refused rather than answered

- **A path outside the root.** `..` is resolved, not refused: it steps up one component and stops at
  the root, so `..` from `/` is `/` and no path climbs out - which is what a chroot does. A path whose
  parent resolves through a host symlink to somewhere outside the root, or whose last component is a
  symlink, is refused.
- **No root at all.** Without one the guest has its three streams and `/dev/null`, and every other
  path is refused by name. That is the conservative default: a file model with no root is a guest
  that can read the host's disk.
- **A directory descriptor other than `AT_FDCWD`.** There are no directory descriptors to name yet.
- **An open mode this emulator does not implement**, named by its bits: `O_PATH` and the rest of the
  `O_*` space are refused rather than silently ignored, because a guest that asked for one thing and
  got another has been lied to.

A path that is inside the root and does not exist is a different thing: that is a true `ENOENT`,
answered as a kernel answers it, and the host's own refusals (`EACCES`, `EISDIR`) come back as the
errno a kernel would return rather than as a refusal.

## The fixtures and what they prove

`guest/file_read.rs` opens `/hello.txt`, reads it into its own memory and writes the bytes to
standard output. Exit status 0 when all three succeeded, 3, 4 or 5 when the open, the read or the
write failed. Run against a root holding `from the file model\n`:

```text
syscall openat(0xffffffffffffff9c, 0x200190, 0x0, 0x0, 0x0, 0x0) -> 0x3
syscall read(0x3, 0x220250, 0x40, 0x0, 0x0, 0x0) -> 0x14
syscall write(0x1, 0x220250, 0x14, 0x0, 0x0, 0x0) -> 0x14
syscall exit(0x0, 0x220250, 0x14, 0x0, 0x0, 0x0) -> 0x0
summary exit=0 fault_address=none steps=30 translations=4 entries=4 syscalls=4 out_bytes=20
```

and the twenty bytes on standard output are the file's. The tests around it:

- `a_guest_reads_a_file_under_the_root_it_was_given` - the bytes, the exit status, the four calls.
- `the_root_is_the_only_directory_the_guest_can_reach` - a root without the file answers `ENOENT`,
  which is a true answer, and the fixture's own status 3 says it noticed.
- `without_a_root_the_guest_has_no_files` - the run stops on `openat`, and the refusal names the path
  and says there is no root.
- `the_root_holds_files_the_test_writes_between_runs` - the file is read when the run happens, not
  remembered from the last one.
- In `maabar_core::syscall`: `a_path_that_leaves_the_root_is_refused_rather_than_resolved` (three
  escapes, and a readable path in the same root so the refusal is about the escape),
  `a_file_is_read_written_seeked_and_reported_through_its_descriptor` (read, seek back, seek to the
  end, `fstat`'s mode and size, a write that lands in the host file, a close that makes the next read
  `EBADF`), and `an_open_mode_this_emulator_does_not_implement_is_refused_by_name`.

The round-trip test is the one that could quietly pass: a read, a seek and a write that all returned
the right count could still be three calls on nothing. It checks the bytes in the guest's memory and
the bytes in the host file, which are two places a wrong answer would show.

## What this milestone does not claim

- No `symlinkat`, `linkat`, `fchmodat` or `utimensat`: they are refused by number as before.
- `..` resolves but is not checked against the host's own links above the root: a directory inside
  the root that is a symlink to a directory outside it is refused when it is the last component, and
  a path through one is refused by the parent check, but the two together are the whole of what a
  single check can promise.
- No pipes, sockets, or devices beyond `/dev/null`. `ioctl` still answers `ENOTTY` for everything.
- No permissions or ownership: `fstat` reports `-1` for user and group, as it did for the streams,
  and the host's own permissions are what decide an open.
- No `readlinkat`, `statx`, `renameat`, `unlinkat` or `newfstatat` of a real path: they are refused
  by number as before.
- The root is not a jail. It refuses the escapes it knows - a symlinked last component, a parent that
  canonicalises outside - and a host filesystem that changes under the run is not something a single
  check can promise anything about.
