//! The guest's ABI numbers, kept where a test can pin them.
//!
//! A guest is an AArch64 Linux program, so the numbers it passes in registers are
//! that kernel's numbers: `asm-generic`'s, which AArch64 uses whole rather than
//! overriding. They are not the numbers of the machine that builds or runs this
//! emulator. On x86 `O_DIRECTORY` is `0x10000`, which on an AArch64 guest is
//! `O_DIRECT`, and `O_NOFOLLOW` is `0x20000`, which here is `O_LARGEFILE`; read with
//! the host's table, `busybox ls /` asking for `0x4800`
//! (`O_DIRECTORY|O_NONBLOCK`) was told it had named an open mode nothing
//! implements, and never reached the directory it asked for.
//!
//! So the numbers live here, spelled the guest's way, and the test at the bottom
//! pins them to their values. Pinning is the point: comparing them to a host header
//! would agree with any mistake this file made, and there is no AArch64 kernel
//! header on the machine that builds this tree. `guest/abi.rs` is the fixtures' copy
//! of the same table, and `maabar-tests/tests/guest_abi.rs` asserts the two agree
//! name by name, so a fixture cannot ask for one flag and be understood as another.

/// The open flags, as `asm-generic/fcntl.h` spells them for a 64-bit AArch64 guest.
pub mod open {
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
}

#[cfg(test)]
mod tests {
    use super::open::*;

    /// The open flags are pinned to the numbers an AArch64 kernel uses.
    ///
    /// Written as literals on both sides on purpose: the point is that the number
    /// this emulator compares a guest's register against is the number the guest's
    /// own ABI says it is, and nothing on this host can be asked whether that is
    /// true. The four that carry the lesson are `O_DIRECTORY`, `O_NOFOLLOW`,
    /// `O_DIRECT` and `O_LARGEFILE`: each is the host's number for a different flag,
    /// so a table written from the host's headers reads every one of them as
    /// something the guest did not ask for.
    #[test]
    fn the_open_flags_are_the_aarch64_numbers() {
        assert_eq!(O_ACCMODE, 0o3);
        assert_eq!(O_RDONLY, 0o0);
        assert_eq!(O_WRONLY, 0o1);
        assert_eq!(O_RDWR, 0o2);
        assert_eq!(O_CREAT, 0o100);
        assert_eq!(O_EXCL, 0o200);
        assert_eq!(O_NOCTTY, 0o400);
        assert_eq!(O_TRUNC, 0o1000);
        assert_eq!(O_APPEND, 0o2000);
        assert_eq!(O_NONBLOCK, 0o4000);
        assert_eq!(O_DSYNC, 0o10000);
        assert_eq!(O_ASYNC, 0o20000);
        assert_eq!(O_DIRECTORY, 0o40000);
        assert_eq!(O_NOFOLLOW, 0o100000);
        assert_eq!(O_DIRECT, 0o200000);
        assert_eq!(O_LARGEFILE, 0o400000);
        assert_eq!(O_NOATIME, 0o1000000);
        assert_eq!(O_CLOEXEC, 0o2000000);
        assert_eq!(O_SYNC, 0o4010000);
        assert_eq!(O_PATH, 0o10000000);
        assert_eq!(O_TMPFILE, 0o20040000);
        // The composition the kernel's header writes as an expression, so the
        // composed value cannot quietly stop being the two bits it is made of.
        assert_eq!(O_SYNC, 0o4000000 | O_DSYNC);
        assert_eq!(O_TMPFILE, 0o20000000 | O_DIRECTORY);
        assert_eq!(O_ACCMODE, O_RDONLY | O_WRONLY | O_RDWR);
        // And the one that started this: the host's `O_DIRECTORY` is a guest's
        // `O_DIRECT`, which is why a fixture built from a host header asked for the
        // wrong open.
        assert_eq!(O_DIRECT, 0x1_0000);
        assert_ne!(O_DIRECTORY, 0x1_0000);
    }
}
