//! The fixtures and the emulator have to agree on the guest's open flags.
//!
//! `guest/abi.rs` is the fixtures' header: the one place a fixture gets an `O_*`
//! number from, so a fixture compiled on a machine whose own headers say something
//! else still describes an AArch64 guest. `crates/maabar-core/src/abi.rs` is the
//! emulator's copy of the same table. They are two tables on purpose - a fixture
//! must not have to build the emulator to name a flag, and the emulator must not
//! read the fixture tree at run time - and two tables that nobody compares drift.
//!
//! The drift is not hypothetical. Two fixtures opened a directory with `0x10000`,
//! which is the number a host's headers give `O_DIRECTORY`; on this guest `0x10000`
//! is `O_DIRECT`, so both fixtures asked for a direct-I/O open and the emulator
//! refused them, correctly, for naming an open mode it does not implement. Nothing
//! in either tree was wrong on its own. The two trees disagreed, and no test looked
//! at both.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "../../../guest/abi.rs"]
mod guest_abi;

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// Every `pub const <prefix>...: u64 = ...;` in a source file, by name.
fn open_flags_in(path: &Path, prefix: &str) -> BTreeMap<String, u64> {
    let source =
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut flags = BTreeMap::new();
    for line in source.lines() {
        let Some(rest) = line.trim().strip_prefix("pub const ") else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(prefix) else {
            continue;
        };
        let Some((name, value)) = rest.split_once(": u64 = ") else {
            continue;
        };
        let value = value.trim_end_matches(';').trim().replace('_', "");
        let number = match value.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16),
            None => value.parse(),
        }
        .unwrap_or_else(|error| panic!("O_{name} = {value}: {error}"));
        flags.insert(format!("{prefix}{name}"), number);
    }
    flags
}

/// The fixture header and the emulator's table carry the same flags at the same
/// numbers.
///
/// This reads both files rather than comparing a list of names, so a flag added to
/// one table and not the other fails here instead of waiting for a fixture to ask
/// for it. The typed comparison below is the same fact for the names this test
/// knows; this one is the fact for the names it does not.
#[test]
fn the_fixture_header_and_the_emulator_name_the_same_flags() {
    let root = repository_root();
    let guest = open_flags_in(&root.join("guest/abi.rs"), "O_");
    let emulator = open_flags_in(&root.join("crates/maabar-core/src/abi.rs"), "O_");
    assert!(!guest.is_empty(), "the fixture header names no flags");
    assert_eq!(
        guest.keys().collect::<Vec<_>>(),
        emulator.keys().collect::<Vec<_>>(),
        "the two tables name different flags"
    );
    for (name, number) in &guest {
        assert_eq!(
            Some(number),
            emulator.get(name),
            "{name}: the fixture header says {number:#x}, the emulator says {:#x}",
            emulator.get(name).copied().unwrap_or(0)
        );
    }
}

/// The fixture header's numbers, read through the header itself.
///
/// The scan above proves the two tables match; this proves the header a fixture
/// actually includes holds the numbers it is documented to hold, so a fixture and
/// the emulator cannot agree on a wrong value.
#[test]
fn the_fixture_header_holds_the_aarch64_numbers() {
    assert_eq!(guest_abi::O_ACCMODE, 0o3);
    assert_eq!(guest_abi::O_RDONLY, 0o0);
    assert_eq!(guest_abi::O_WRONLY, 0o1);
    assert_eq!(guest_abi::O_RDWR, 0o2);
    assert_eq!(guest_abi::O_CREAT, 0o100);
    assert_eq!(guest_abi::O_EXCL, 0o200);
    assert_eq!(guest_abi::O_NOCTTY, 0o400);
    assert_eq!(guest_abi::O_TRUNC, 0o1000);
    assert_eq!(guest_abi::O_APPEND, 0o2000);
    assert_eq!(guest_abi::O_NONBLOCK, 0o4000);
    assert_eq!(guest_abi::O_DSYNC, 0o10000);
    assert_eq!(guest_abi::O_ASYNC, 0o20000);
    assert_eq!(guest_abi::O_DIRECTORY, 0o40000);
    assert_eq!(guest_abi::O_NOFOLLOW, 0o100000);
    assert_eq!(guest_abi::O_DIRECT, 0o200000);
    assert_eq!(guest_abi::O_LARGEFILE, 0o400000);
    assert_eq!(guest_abi::O_NOATIME, 0o1000000);
    assert_eq!(guest_abi::O_CLOEXEC, 0o2000000);
    assert_eq!(guest_abi::O_SYNC, 0o4010000);
    assert_eq!(guest_abi::O_PATH, 0o10000000);
    assert_eq!(guest_abi::O_TMPFILE, 0o20040000);
    // The one that caused this: the number a host's headers call `O_DIRECTORY` is
    // a guest's `O_DIRECT`.
    assert_eq!(guest_abi::O_DIRECT, 0x1_0000);
}

/// The two syscall tables name the same calls at the same numbers.
///
/// The same argument as the open flags, with a worse failure: a wrong open flag is
/// refused by name, while a wrong syscall number calls a different syscall and comes
/// back with a plausible answer. Six entries in the emulator's answered table and
/// ten in its refusal table disagreed with the guest's own header when this test was
/// written, and nothing in either tree could see it.
#[test]
fn the_fixture_header_and_the_emulator_agree_on_every_syscall_number() {
    let root = repository_root();
    let guest = open_flags_in(&root.join("guest/abi.rs"), "SYS_");
    let emulator = open_flags_in(&root.join("crates/maabar-core/src/abi.rs"), "SYS_");
    assert!(
        !guest.is_empty(),
        "the fixture header names no syscall numbers"
    );
    assert_eq!(
        guest.keys().collect::<Vec<_>>(),
        emulator.keys().collect::<Vec<_>>(),
        "the two tables name different syscalls"
    );
    for (name, number) in &guest {
        assert_eq!(
            Some(number),
            emulator.get(name),
            "{name}: the fixture header says {number}, the emulator says {}",
            emulator.get(name).copied().unwrap_or(0)
        );
    }
}

/// The two syscall tables compared as data, constant by constant.
///
/// The scan above compares them as text, which catches a name that exists in one
/// file and not the other, and which a comment, a reordering or a constant spelled
/// differently in the two files could fool. This is the half that cannot be fooled:
/// both tables are items in this test target - the emulator's through its crate,
/// the fixtures' through `guest/abi.rs` - so a constant removed, renamed or given a
/// different value on either side fails to compile or fails here.
#[test]
fn the_two_syscall_tables_are_the_same_data() {
    use maabar_core::abi::syscall as emulator;
    assert_eq!(guest_abi::syscall::SYS_ACCEPT, emulator::SYS_ACCEPT);
    assert_eq!(guest_abi::syscall::SYS_ACCEPT4, emulator::SYS_ACCEPT4);
    assert_eq!(guest_abi::syscall::SYS_BIND, emulator::SYS_BIND);
    assert_eq!(guest_abi::syscall::SYS_BRK, emulator::SYS_BRK);
    assert_eq!(guest_abi::syscall::SYS_CHDIR, emulator::SYS_CHDIR);
    assert_eq!(
        guest_abi::syscall::SYS_CLOCK_GETTIME,
        emulator::SYS_CLOCK_GETTIME
    );
    assert_eq!(guest_abi::syscall::SYS_CLONE, emulator::SYS_CLONE);
    assert_eq!(guest_abi::syscall::SYS_CLOSE, emulator::SYS_CLOSE);
    assert_eq!(guest_abi::syscall::SYS_CONNECT, emulator::SYS_CONNECT);
    assert_eq!(guest_abi::syscall::SYS_DUP, emulator::SYS_DUP);
    assert_eq!(guest_abi::syscall::SYS_DUP3, emulator::SYS_DUP3);
    assert_eq!(guest_abi::syscall::SYS_EXECVE, emulator::SYS_EXECVE);
    assert_eq!(guest_abi::syscall::SYS_EXIT, emulator::SYS_EXIT);
    assert_eq!(guest_abi::syscall::SYS_EXIT_GROUP, emulator::SYS_EXIT_GROUP);
    assert_eq!(guest_abi::syscall::SYS_FCHMOD, emulator::SYS_FCHMOD);
    assert_eq!(guest_abi::syscall::SYS_FCHMODAT, emulator::SYS_FCHMODAT);
    assert_eq!(guest_abi::syscall::SYS_FCHOWN, emulator::SYS_FCHOWN);
    assert_eq!(guest_abi::syscall::SYS_FCHOWNAT, emulator::SYS_FCHOWNAT);
    assert_eq!(guest_abi::syscall::SYS_FCNTL, emulator::SYS_FCNTL);
    assert_eq!(guest_abi::syscall::SYS_FSTAT, emulator::SYS_FSTAT);
    assert_eq!(guest_abi::syscall::SYS_FSTATFS, emulator::SYS_FSTATFS);
    assert_eq!(guest_abi::syscall::SYS_FUTEX, emulator::SYS_FUTEX);
    assert_eq!(guest_abi::syscall::SYS_GETCWD, emulator::SYS_GETCWD);
    assert_eq!(guest_abi::syscall::SYS_GETDENTS64, emulator::SYS_GETDENTS64);
    assert_eq!(guest_abi::syscall::SYS_GETEGID, emulator::SYS_GETEGID);
    assert_eq!(guest_abi::syscall::SYS_GETEUID, emulator::SYS_GETEUID);
    assert_eq!(guest_abi::syscall::SYS_GETGID, emulator::SYS_GETGID);
    assert_eq!(
        guest_abi::syscall::SYS_GETPEERNAME,
        emulator::SYS_GETPEERNAME
    );
    assert_eq!(guest_abi::syscall::SYS_GETPID, emulator::SYS_GETPID);
    assert_eq!(guest_abi::syscall::SYS_GETPPID, emulator::SYS_GETPPID);
    assert_eq!(guest_abi::syscall::SYS_GETRANDOM, emulator::SYS_GETRANDOM);
    assert_eq!(guest_abi::syscall::SYS_GETRLIMIT, emulator::SYS_GETRLIMIT);
    assert_eq!(
        guest_abi::syscall::SYS_GETSOCKNAME,
        emulator::SYS_GETSOCKNAME
    );
    assert_eq!(guest_abi::syscall::SYS_GETSOCKOPT, emulator::SYS_GETSOCKOPT);
    assert_eq!(
        guest_abi::syscall::SYS_GETTIMEOFDAY,
        emulator::SYS_GETTIMEOFDAY
    );
    assert_eq!(guest_abi::syscall::SYS_GETUID, emulator::SYS_GETUID);
    assert_eq!(guest_abi::syscall::SYS_IOCTL, emulator::SYS_IOCTL);
    assert_eq!(guest_abi::syscall::SYS_KILL, emulator::SYS_KILL);
    assert_eq!(guest_abi::syscall::SYS_LINKAT, emulator::SYS_LINKAT);
    assert_eq!(guest_abi::syscall::SYS_LISTEN, emulator::SYS_LISTEN);
    assert_eq!(guest_abi::syscall::SYS_LSEEK, emulator::SYS_LSEEK);
    assert_eq!(guest_abi::syscall::SYS_MKDIRAT, emulator::SYS_MKDIRAT);
    assert_eq!(guest_abi::syscall::SYS_MMAP, emulator::SYS_MMAP);
    assert_eq!(guest_abi::syscall::SYS_MPROTECT, emulator::SYS_MPROTECT);
    assert_eq!(guest_abi::syscall::SYS_MUNMAP, emulator::SYS_MUNMAP);
    assert_eq!(guest_abi::syscall::SYS_NEWFSTATAT, emulator::SYS_NEWFSTATAT);
    assert_eq!(guest_abi::syscall::SYS_OPENAT, emulator::SYS_OPENAT);
    assert_eq!(guest_abi::syscall::SYS_PIPE2, emulator::SYS_PIPE2);
    assert_eq!(guest_abi::syscall::SYS_PPOLL, emulator::SYS_PPOLL);
    assert_eq!(guest_abi::syscall::SYS_PRCTL, emulator::SYS_PRCTL);
    assert_eq!(guest_abi::syscall::SYS_PREAD64, emulator::SYS_PREAD64);
    assert_eq!(guest_abi::syscall::SYS_PREADV, emulator::SYS_PREADV);
    assert_eq!(guest_abi::syscall::SYS_PRLIMIT64, emulator::SYS_PRLIMIT64);
    assert_eq!(guest_abi::syscall::SYS_PSELECT6, emulator::SYS_PSELECT6);
    assert_eq!(guest_abi::syscall::SYS_PWRITE64, emulator::SYS_PWRITE64);
    assert_eq!(guest_abi::syscall::SYS_PWRITEV, emulator::SYS_PWRITEV);
    assert_eq!(guest_abi::syscall::SYS_READ, emulator::SYS_READ);
    assert_eq!(guest_abi::syscall::SYS_READLINKAT, emulator::SYS_READLINKAT);
    assert_eq!(guest_abi::syscall::SYS_RECVMSG, emulator::SYS_RECVMSG);
    assert_eq!(guest_abi::syscall::SYS_RENAMEAT, emulator::SYS_RENAMEAT);
    assert_eq!(guest_abi::syscall::SYS_RENAMEAT2, emulator::SYS_RENAMEAT2);
    assert_eq!(guest_abi::syscall::SYS_RSEQ, emulator::SYS_RSEQ);
    assert_eq!(
        guest_abi::syscall::SYS_RT_SIGACTION,
        emulator::SYS_RT_SIGACTION
    );
    assert_eq!(
        guest_abi::syscall::SYS_RT_SIGPROCMASK,
        emulator::SYS_RT_SIGPROCMASK
    );
    assert_eq!(
        guest_abi::syscall::SYS_RT_SIGRETURN,
        emulator::SYS_RT_SIGRETURN
    );
    assert_eq!(guest_abi::syscall::SYS_FACCESSAT, emulator::SYS_FACCESSAT);
    assert_eq!(guest_abi::syscall::SYS_SENDFILE, emulator::SYS_SENDFILE);
    assert_eq!(guest_abi::syscall::SYS_SENDMSG, emulator::SYS_SENDMSG);
    assert_eq!(
        guest_abi::syscall::SYS_SET_ROBUST_LIST,
        emulator::SYS_SET_ROBUST_LIST
    );
    assert_eq!(
        guest_abi::syscall::SYS_SET_TID_ADDRESS,
        emulator::SYS_SET_TID_ADDRESS
    );
    assert_eq!(guest_abi::syscall::SYS_SETGID, emulator::SYS_SETGID);
    assert_eq!(guest_abi::syscall::SYS_SETREGID, emulator::SYS_SETREGID);
    assert_eq!(guest_abi::syscall::SYS_SETRESGID, emulator::SYS_SETRESGID);
    assert_eq!(guest_abi::syscall::SYS_SETRESUID, emulator::SYS_SETRESUID);
    assert_eq!(guest_abi::syscall::SYS_SETREUID, emulator::SYS_SETREUID);
    assert_eq!(guest_abi::syscall::SYS_SETSOCKOPT, emulator::SYS_SETSOCKOPT);
    assert_eq!(guest_abi::syscall::SYS_SETUID, emulator::SYS_SETUID);
    assert_eq!(guest_abi::syscall::SYS_SHUTDOWN, emulator::SYS_SHUTDOWN);
    assert_eq!(
        guest_abi::syscall::SYS_SIGALTSTACK,
        emulator::SYS_SIGALTSTACK
    );
    assert_eq!(guest_abi::syscall::SYS_SOCKET, emulator::SYS_SOCKET);
    assert_eq!(guest_abi::syscall::SYS_SOCKETPAIR, emulator::SYS_SOCKETPAIR);
    assert_eq!(guest_abi::syscall::SYS_SPLICE, emulator::SYS_SPLICE);
    assert_eq!(guest_abi::syscall::SYS_STATFS, emulator::SYS_STATFS);
    assert_eq!(guest_abi::syscall::SYS_SYMLINKAT, emulator::SYS_SYMLINKAT);
    assert_eq!(guest_abi::syscall::SYS_SYSINFO, emulator::SYS_SYSINFO);
    assert_eq!(guest_abi::syscall::SYS_TEE, emulator::SYS_TEE);
    assert_eq!(guest_abi::syscall::SYS_TGKILL, emulator::SYS_TGKILL);
    assert_eq!(guest_abi::syscall::SYS_TKILL, emulator::SYS_TKILL);
    assert_eq!(guest_abi::syscall::SYS_TRUNCATE, emulator::SYS_TRUNCATE);
    assert_eq!(guest_abi::syscall::SYS_UNAME, emulator::SYS_UNAME);
    assert_eq!(guest_abi::syscall::SYS_UNLINKAT, emulator::SYS_UNLINKAT);
    assert_eq!(guest_abi::syscall::SYS_UTIMENSAT, emulator::SYS_UTIMENSAT);
    assert_eq!(guest_abi::syscall::SYS_VMSPLICE, emulator::SYS_VMSPLICE);
    assert_eq!(guest_abi::syscall::SYS_WAIT4, emulator::SYS_WAIT4);
    assert_eq!(guest_abi::syscall::SYS_WRITE, emulator::SYS_WRITE);
    assert_eq!(guest_abi::syscall::SYS_WRITEV, emulator::SYS_WRITEV);
}
