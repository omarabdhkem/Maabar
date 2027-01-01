// The guest's `O_*` numbers, in one place, for the fixtures that name them.
//
// These are the numbers an AArch64 Linux kernel reads out of a register: the
// `asm-generic` values, which AArch64 uses whole. They are not the numbers of the
// machine that builds these fixtures, and they must never come from its headers.
// On x86 `O_DIRECTORY` is `0x10000`, and on an AArch64 guest `0x10000` is
// `O_DIRECT`; a fixture built with the host's number asks the emulator for a
// direct-I/O open of a directory, which is a question no guest ever asks. That is
// what happened: two fixtures opened a listing with `0x10000`, and the emulator
// refused them, correctly, for naming `O_DIRECT`.
//
// So a fixture names a flag here and hands it to the assembly as a `global_asm!`
// constant operand, which keeps the number out of the fixture's text. The
// emulator's copy of the same table is `crates/maabar-core/src/abi.rs`, and
// `maabar-tests/tests/guest_abi.rs` asserts the two agree name by name, so a
// fixture and the emulator cannot drift apart without a test failing.
//
//
// These are plain comments rather than `//!` module documentation because a fixture
// `include!`s this file into a `mod`, and an inner attribute is not allowed in an
// included file.
//
// The other numbers a fixture passes are still written as literals in the fixture
// that uses them: syscall numbers, `AT_*`, `PROT_*`, `MAP_*`, `F_*`, `DT_*` and
// the errno values it expects back. This header covers the open flags, which is
// where the two ABIs first disagreed.

/// `O_ACCMODE`: the two bits that name read, write or both.
pub const O_ACCMODE: u64 = 0x3;
/// Read-only, the value zero, so a flag word without it still means read.
pub const O_RDONLY: u64 = 0x0;
pub const O_WRONLY: u64 = 0x1;
pub const O_RDWR: u64 = 0x2;
pub const O_CREAT: u64 = 0x40;
pub const O_EXCL: u64 = 0x80;
/// No controlling terminal: the opposite of what a host header's `0x100` means.
pub const O_NOCTTY: u64 = 0x100;
pub const O_TRUNC: u64 = 0x200;
pub const O_APPEND: u64 = 0x400;
pub const O_NONBLOCK: u64 = 0x800;
pub const O_DSYNC: u64 = 0x1000;
/// `FASYNC` in the kernel's spelling: signal the owner when the descriptor is ready.
pub const O_ASYNC: u64 = 0x2000;
/// A directory: `0x4000` here, where a host header says `0x10000`.
pub const O_DIRECTORY: u64 = 0x4000;
/// Refuse a final symlink: `0x8000` here, where a host header says `0x20000`.
pub const O_NOFOLLOW: u64 = 0x8000;
/// Direct I/O: `0x10000` here, which is a host header's `O_DIRECTORY`.
pub const O_DIRECT: u64 = 0x1_0000;
pub const O_LARGEFILE: u64 = 0x2_0000;
pub const O_NOATIME: u64 = 0x4_0000;
pub const O_CLOEXEC: u64 = 0x8_0000;
/// `O_SYNC` is `O_DSYNC` plus the bit that asks for the metadata too.
pub const O_SYNC: u64 = 0x10_1000;
pub const O_PATH: u64 = 0x20_0000;
/// `O_TMPFILE` is a directory open with a bit above it: unnamed, deleted on close.
pub const O_TMPFILE: u64 = 0x40_4000;
