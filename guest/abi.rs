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

// The syscall numbers, from `include/uapi/asm-generic/unistd.h`, which
// `arch/arm64/include/asm/unistd.h` includes whole - so the file that governs a
// guest here is the generic one, not an arch-specific table. A fixture that writes
// `mov x8, #56` is describing the machine it was built on, not the machine it is
// for; a wrong number calls a different syscall and comes back with a plausible
// answer. `open`, `stat` and `lstat` are deliberately absent: they exist only in the
// 1024-and-up block arm64 reserves and never issues, and a program calls `openat`,
// `newfstatat` and `statx`.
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
