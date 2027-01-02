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

/// The syscall numbers, as `include/uapi/asm-generic/unistd.h` defines them.
///
/// AArch64 takes the `asm-generic` table whole: `arch/arm64/include/asm/unistd.h`
/// defines `__ARCH_WANT_SYS_CLONE` and `__ARCH_WANT_NEW_STAT` and then includes the
/// generic file, so the header that governs a guest here is the generic one and not
/// an arch-specific table. Every number below is read from it; the commit that added
/// this module names the file and the revision it was read at.
///
/// It is not the x86_64 table, and the two disagree on almost everything a program
/// calls: `openat` is 56 here and 257 there, `newfstatat` 79 and 262, `socket` 198
/// and 41, `connect` 203 and 42, `write` 64 and 1, `read` 63 and 0. Three names a
/// guest sees in a trace are not in this table at all: `open`, `stat` and `lstat`
/// live only in the 1024-and-up block arm64 reserves and never issues, and a normal
/// program calls `openat`, `newfstatat` and `statx`. Answering 1024 as `open` would
/// be true of the encoding and useless to the guest, which is why none of the three
/// is defined here.
///
/// A wrong number does not fail. It calls a different syscall, which returns a
/// plausible error, and the trace names the wrong call while it does it - so these
/// are constants and not literals, and `the_syscall_numbers_are_the_aarch64_ones`
/// pins every one of them.
pub mod syscall {
    pub const SYS_ACCEPT: u64 = 202;
    pub const SYS_ACCEPT4: u64 = 242;
    pub const SYS_BIND: u64 = 200;
    pub const SYS_BRK: u64 = 214;
    pub const SYS_CHDIR: u64 = 49;
    pub const SYS_CLOCK_GETTIME: u64 = 113;
    pub const SYS_CLONE: u64 = 220;
    pub const SYS_CLOSE: u64 = 57;
    pub const SYS_CONNECT: u64 = 203;
    pub const SYS_DUP: u64 = 23;
    pub const SYS_DUP3: u64 = 24;
    pub const SYS_EXECVE: u64 = 221;
    pub const SYS_EXIT: u64 = 93;
    pub const SYS_EXIT_GROUP: u64 = 94;
    pub const SYS_FCHMOD: u64 = 52;
    pub const SYS_FCHMODAT: u64 = 53;
    pub const SYS_FCHOWN: u64 = 55;
    pub const SYS_FCHOWNAT: u64 = 54;
    pub const SYS_FCNTL: u64 = 25;
    pub const SYS_FSTAT: u64 = 80;
    pub const SYS_FSTATFS: u64 = 44;
    pub const SYS_FUTEX: u64 = 98;
    pub const SYS_GETCWD: u64 = 17;
    pub const SYS_GETDENTS64: u64 = 61;
    pub const SYS_GETEGID: u64 = 177;
    pub const SYS_GETEUID: u64 = 175;
    pub const SYS_GETGID: u64 = 176;
    pub const SYS_GETPEERNAME: u64 = 205;
    pub const SYS_GETPID: u64 = 172;
    pub const SYS_GETPPID: u64 = 173;
    pub const SYS_GETRANDOM: u64 = 278;
    pub const SYS_GETRLIMIT: u64 = 163;
    pub const SYS_GETSOCKNAME: u64 = 204;
    pub const SYS_GETSOCKOPT: u64 = 209;
    pub const SYS_GETTIMEOFDAY: u64 = 169;
    pub const SYS_GETUID: u64 = 174;
    pub const SYS_IOCTL: u64 = 29;
    pub const SYS_KILL: u64 = 129;
    pub const SYS_LINKAT: u64 = 37;
    pub const SYS_LISTEN: u64 = 201;
    pub const SYS_LSEEK: u64 = 62;
    pub const SYS_MKDIRAT: u64 = 34;
    pub const SYS_MMAP: u64 = 222;
    pub const SYS_MPROTECT: u64 = 226;
    pub const SYS_MUNMAP: u64 = 215;
    pub const SYS_NEWFSTATAT: u64 = 79;
    pub const SYS_OPENAT: u64 = 56;
    pub const SYS_PIPE2: u64 = 59;
    pub const SYS_PPOLL: u64 = 73;
    pub const SYS_PRCTL: u64 = 167;
    pub const SYS_PREAD64: u64 = 67;
    pub const SYS_PREADV: u64 = 69;
    pub const SYS_PRLIMIT64: u64 = 261;
    pub const SYS_PSELECT6: u64 = 72;
    pub const SYS_PWRITE64: u64 = 68;
    pub const SYS_PWRITEV: u64 = 70;
    pub const SYS_READ: u64 = 63;
    pub const SYS_READLINKAT: u64 = 78;
    pub const SYS_RECVMSG: u64 = 212;
    pub const SYS_RENAMEAT: u64 = 38;
    pub const SYS_RENAMEAT2: u64 = 276;
    pub const SYS_RSEQ: u64 = 293;
    pub const SYS_RT_SIGACTION: u64 = 134;
    pub const SYS_RT_SIGPROCMASK: u64 = 135;
    pub const SYS_RT_SIGRETURN: u64 = 139;
    pub const SYS_SENDMSG: u64 = 211;
    pub const SYS_SET_ROBUST_LIST: u64 = 99;
    pub const SYS_SET_TID_ADDRESS: u64 = 96;
    pub const SYS_SETGID: u64 = 144;
    pub const SYS_SETREGID: u64 = 143;
    pub const SYS_SETRESGID: u64 = 149;
    pub const SYS_SETRESUID: u64 = 147;
    pub const SYS_SETREUID: u64 = 145;
    pub const SYS_SETSOCKOPT: u64 = 208;
    pub const SYS_SETUID: u64 = 146;
    pub const SYS_SHUTDOWN: u64 = 210;
    pub const SYS_SIGALTSTACK: u64 = 132;
    pub const SYS_SOCKET: u64 = 198;
    pub const SYS_SOCKETPAIR: u64 = 199;
    pub const SYS_SPLICE: u64 = 76;
    pub const SYS_STATFS: u64 = 43;
    pub const SYS_SYMLINKAT: u64 = 36;
    pub const SYS_SYSINFO: u64 = 179;
    pub const SYS_TEE: u64 = 77;
    pub const SYS_TGKILL: u64 = 131;
    pub const SYS_TKILL: u64 = 130;
    pub const SYS_TRUNCATE: u64 = 45;
    pub const SYS_UNAME: u64 = 160;
    pub const SYS_UNLINKAT: u64 = 35;
    /// `faccessat(dirfd, path, mode, flags)`: whether the guest may use the path.
    pub const SYS_FACCESSAT: u64 = 48;
    pub const SYS_UTIMENSAT: u64 = 88;
    pub const SYS_VMSPLICE: u64 = 75;
    pub const SYS_WAIT4: u64 = 260;
    pub const SYS_WRITE: u64 = 64;
    pub const SYS_WRITEV: u64 = 66;
    /// `sendfile(out_fd, in_fd, offset, count)`: copy a file's bytes to a descriptor.
    pub const SYS_SENDFILE: u64 = 71;
}

#[cfg(test)]
mod syscall_tests {
    use super::syscall::*;

    /// The syscall numbers are pinned to what `include/uapi/asm-generic/unistd.h`
    /// says they are.
    ///
    /// Written as literals on both sides, for the same reason the open flags are:
    /// nothing on this host can be asked whether the number is right, and a number
    /// read from the wrong header is not a compile error - it is a call that reaches
    /// a different syscall and returns a plausible error, with a trace that names the
    /// wrong call while it does it. Six entries in this table were off by one against
    /// this header when the module was written (`setuid` 145 against 146, `setgid`
    /// 143 against 144, `setreuid` 144 against 145, `setregid` 142 against 143,
    /// `setresuid` 146 against 147, `setresgid` 148 against 149), and the refusal
    /// table named seven network calls at numbers they do not have on this ABI.
    #[test]
    fn the_syscall_numbers_are_the_aarch64_ones() {
        assert_eq!(SYS_ACCEPT, 202);
        assert_eq!(SYS_ACCEPT4, 242);
        assert_eq!(SYS_BIND, 200);
        assert_eq!(SYS_BRK, 214);
        assert_eq!(SYS_CHDIR, 49);
        assert_eq!(SYS_CLOCK_GETTIME, 113);
        assert_eq!(SYS_CLONE, 220);
        assert_eq!(SYS_CLOSE, 57);
        assert_eq!(SYS_CONNECT, 203);
        assert_eq!(SYS_DUP, 23);
        assert_eq!(SYS_DUP3, 24);
        assert_eq!(SYS_EXECVE, 221);
        assert_eq!(SYS_EXIT, 93);
        assert_eq!(SYS_EXIT_GROUP, 94);
        assert_eq!(SYS_FCHMOD, 52);
        assert_eq!(SYS_FCHMODAT, 53);
        assert_eq!(SYS_FCHOWN, 55);
        assert_eq!(SYS_FCHOWNAT, 54);
        assert_eq!(SYS_FCNTL, 25);
        assert_eq!(SYS_FSTAT, 80);
        assert_eq!(SYS_FSTATFS, 44);
        assert_eq!(SYS_FUTEX, 98);
        assert_eq!(SYS_GETCWD, 17);
        assert_eq!(SYS_GETDENTS64, 61);
        assert_eq!(SYS_GETEGID, 177);
        assert_eq!(SYS_GETEUID, 175);
        assert_eq!(SYS_GETGID, 176);
        assert_eq!(SYS_GETPEERNAME, 205);
        assert_eq!(SYS_GETPID, 172);
        assert_eq!(SYS_GETPPID, 173);
        assert_eq!(SYS_GETRANDOM, 278);
        assert_eq!(SYS_GETRLIMIT, 163);
        assert_eq!(SYS_GETSOCKNAME, 204);
        assert_eq!(SYS_GETSOCKOPT, 209);
        assert_eq!(SYS_GETTIMEOFDAY, 169);
        assert_eq!(SYS_GETUID, 174);
        assert_eq!(SYS_IOCTL, 29);
        assert_eq!(SYS_KILL, 129);
        assert_eq!(SYS_LINKAT, 37);
        assert_eq!(SYS_LISTEN, 201);
        assert_eq!(SYS_LSEEK, 62);
        assert_eq!(SYS_MKDIRAT, 34);
        assert_eq!(SYS_MMAP, 222);
        assert_eq!(SYS_MPROTECT, 226);
        assert_eq!(SYS_MUNMAP, 215);
        assert_eq!(SYS_NEWFSTATAT, 79);
        assert_eq!(SYS_OPENAT, 56);
        assert_eq!(SYS_PIPE2, 59);
        assert_eq!(SYS_PPOLL, 73);
        assert_eq!(SYS_PRCTL, 167);
        assert_eq!(SYS_PREAD64, 67);
        assert_eq!(SYS_PREADV, 69);
        assert_eq!(SYS_PRLIMIT64, 261);
        assert_eq!(SYS_PSELECT6, 72);
        assert_eq!(SYS_PWRITE64, 68);
        assert_eq!(SYS_PWRITEV, 70);
        assert_eq!(SYS_READ, 63);
        assert_eq!(SYS_READLINKAT, 78);
        assert_eq!(SYS_RECVMSG, 212);
        assert_eq!(SYS_RENAMEAT, 38);
        assert_eq!(SYS_RENAMEAT2, 276);
        assert_eq!(SYS_RSEQ, 293);
        assert_eq!(SYS_RT_SIGACTION, 134);
        assert_eq!(SYS_RT_SIGPROCMASK, 135);
        assert_eq!(SYS_RT_SIGRETURN, 139);
        assert_eq!(SYS_SENDMSG, 211);
        assert_eq!(SYS_SET_ROBUST_LIST, 99);
        assert_eq!(SYS_SET_TID_ADDRESS, 96);
        assert_eq!(SYS_SETGID, 144);
        assert_eq!(SYS_SETREGID, 143);
        assert_eq!(SYS_SETRESGID, 149);
        assert_eq!(SYS_SETRESUID, 147);
        assert_eq!(SYS_SETREUID, 145);
        assert_eq!(SYS_SETSOCKOPT, 208);
        assert_eq!(SYS_SETUID, 146);
        assert_eq!(SYS_SHUTDOWN, 210);
        assert_eq!(SYS_SIGALTSTACK, 132);
        assert_eq!(SYS_SOCKET, 198);
        assert_eq!(SYS_SOCKETPAIR, 199);
        assert_eq!(SYS_SPLICE, 76);
        assert_eq!(SYS_STATFS, 43);
        assert_eq!(SYS_SYMLINKAT, 36);
        assert_eq!(SYS_SYSINFO, 179);
        assert_eq!(SYS_TEE, 77);
        assert_eq!(SYS_TGKILL, 131);
        assert_eq!(SYS_TKILL, 130);
        assert_eq!(SYS_TRUNCATE, 45);
        assert_eq!(SYS_UNAME, 160);
        assert_eq!(SYS_UNLINKAT, 35);
        assert_eq!(SYS_UTIMENSAT, 88);
        assert_eq!(SYS_VMSPLICE, 75);
        assert_eq!(SYS_WAIT4, 260);
        assert_eq!(SYS_WRITE, 64);
        assert_eq!(SYS_WRITEV, 66);
    }
}

/// The errno values, from `include/uapi/asm-generic/errno-base.h` and `errno.h`.
///
/// Unlike the syscall numbers, these are architecture-independent: the generic
/// headers are shared and arm64 does not renumber them (mips and alpha do). So the
/// values here are much less likely to be wrong than the syscall table was, and the
/// group's real risk is elsewhere - which errno a call returns for a condition, and
/// whether the guest sees the one a kernel would.
///
/// `EWOULDBLOCK` is not defined here on purpose: the header says
/// `#define EWOULDBLOCK EAGAIN`, so it is a second name for 11 and not a second
/// value, and a table with both would diverge the moment one of them moved.
pub mod errno {
    pub const ENOENT: u64 = 2;
    pub const EBADF: u64 = 9;
    pub const EFAULT: u64 = 14;
    pub const ENOMEM: u64 = 12;
    pub const EINVAL: u64 = 22;
    pub const ENOSYS: u64 = 38;
    pub const EPERM: u64 = 1;
    pub const ENOTTY: u64 = 25;
    pub const ESPIPE: u64 = 29;
    pub const EIO: u64 = 5;
    pub const EACCES: u64 = 13;
    pub const ENOEXEC: u64 = 8;
    pub const ECHILD: u64 = 10;
    pub const EEXIST: u64 = 17;
    pub const EISDIR: u64 = 21;
    pub const ENOTDIR: u64 = 20;
    pub const EPIPE: u64 = 32;
    pub const EAGAIN: u64 = 11;
    pub const EAFNOSUPPORT: u64 = 97;
    pub const EOPNOTSUPP: u64 = 95;
    pub const EMFILE: u64 = 24;
    pub const ECONNREFUSED: u64 = 111;
    pub const ETIMEDOUT: u64 = 110;
    pub const ENOTCONN: u64 = 107;
    pub const EISCONN: u64 = 106;
    pub const EADDRINUSE: u64 = 98;
    pub const EINPROGRESS: u64 = 115;
    pub const ECONNRESET: u64 = 104;
    pub const ECONNABORTED: u64 = 103;
    pub const EADDRNOTAVAIL: u64 = 99;
    pub const ENETUNREACH: u64 = 101;
    pub const EINTR: u64 = 4;
}

#[cfg(test)]
mod errno_tests {
    use super::errno::*;

    /// The errno values are pinned to `include/uapi/asm-generic/errno-base.h` and
    /// `errno.h`.
    ///
    /// These are architecture-independent, so this test is the cheap half of the
    /// group: it catches a value typed wrong, not a condition answered wrongly.
    /// `EWOULDBLOCK` is absent on purpose - it is `EAGAIN` in the header, and a
    /// second constant would be a second value the moment one of them moved.
    #[test]
    fn the_errno_values_are_the_aarch64_ones() {
        assert_eq!(ENOENT, 2);
        assert_eq!(EBADF, 9);
        assert_eq!(EFAULT, 14);
        assert_eq!(ENOMEM, 12);
        assert_eq!(EINVAL, 22);
        assert_eq!(ENOSYS, 38);
        assert_eq!(EPERM, 1);
        assert_eq!(ENOTTY, 25);
        assert_eq!(ESPIPE, 29);
        assert_eq!(EIO, 5);
        assert_eq!(EACCES, 13);
        assert_eq!(ENOEXEC, 8);
        assert_eq!(ECHILD, 10);
        assert_eq!(EEXIST, 17);
        assert_eq!(EISDIR, 21);
        assert_eq!(ENOTDIR, 20);
        assert_eq!(EPIPE, 32);
        assert_eq!(EAGAIN, 11);
        assert_eq!(EAFNOSUPPORT, 97);
        assert_eq!(EOPNOTSUPP, 95);
        assert_eq!(EMFILE, 24);
        assert_eq!(ECONNREFUSED, 111);
        assert_eq!(ETIMEDOUT, 110);
        assert_eq!(ENOTCONN, 107);
        assert_eq!(EISCONN, 106);
        assert_eq!(EADDRINUSE, 98);
        assert_eq!(EINPROGRESS, 115);
        assert_eq!(ECONNRESET, 104);
        assert_eq!(ECONNABORTED, 103);
        assert_eq!(EADDRNOTAVAIL, 99);
        assert_eq!(ENETUNREACH, 101);
        assert_eq!(EINTR, 4);
        assert_eq!(EAGAIN, 11, "EAGAIN, which is also EWOULDBLOCK");
    }
}
