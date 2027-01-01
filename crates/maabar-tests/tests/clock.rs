//! The guest's clock, as the guest reads it.
//!
//! `clock_probe` writes three eight-byte values: the seconds `clock_gettime` answers,
//! the seconds `gettimeofday` answers, and `st_mtim.tv_sec` for a file the run was given.
//! The first two are compared with the host's own clock at the same moment, within a
//! window rather than for equality, because a clock that answers a plausible constant is
//! the expensive failure - nothing about the number looks wrong, and only a comparison
//! catches it.

mod common;

use common::guest;

use std::time::{SystemTime, UNIX_EPOCH};

use maabar_core::{Image, run_image_with_root};

/// The two clocks may not disagree with the host by more than this, in seconds.
const WINDOW: u64 = 120;

#[test]
fn the_guest_clock_is_the_host_clock() {
    let directory = std::env::temp_dir().join(format!("maabar-clock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("create the root");
    std::fs::write(directory.join("data.txt"), b"three").expect("write the file");

    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the host clock is after the epoch")
        .as_secs();
    let image = Image::parse(&guest("clock_probe")).expect("parse");
    let run = run_image_with_root(&image, None, [0; 6], Some(&directory)).expect("the run ends");
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the host clock is after the epoch")
        .as_secs();

    assert_eq!(run.stdout.len(), 24, "three eight-byte values came out");
    let value = |index: usize| {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&run.stdout[index * 8..index * 8 + 8]);
        u64::from_le_bytes(bytes)
    };
    for (name, seconds) in [("clock_gettime", value(0)), ("gettimeofday", value(1))] {
        assert!(
            seconds >= before.saturating_sub(WINDOW) && seconds <= after + WINDOW,
            "{name} answered {seconds}, which is not between {before} and {after}"
        );
    }
    let modified = value(2);
    assert_eq!(
        modified,
        std::fs::metadata(directory.join("data.txt"))
            .expect("the host file")
            .modified()
            .expect("a modification time")
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_secs(),
        "the struct's st_mtim.tv_sec is the file's own"
    );
}
