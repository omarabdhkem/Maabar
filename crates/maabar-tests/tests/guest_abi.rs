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
