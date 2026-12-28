//! Milestone 6: a call that returns, and the run that continues after it.
//!
//! The engine surfaces a supervisor call and stops. Answering one with a value
//! means entering the engine again at the instruction after it, and the engine
//! reports no address, so the emulator has to find that instruction itself. These
//! tests are the evidence that it does: what the guest wrote, where it went, and
//! what it saw in `X0` afterwards.

mod common;

use common::guest;

use maabar_core::{Fault, Image, run_image};

#[test]
fn a_write_reaches_the_descriptor_the_guest_named() {
    // `write(1, "hello\n", 6)` and then `exit(0)`. The two calls carry the same
    // encoding, and the write is not the last one in the image.
    let image = Image::parse(&guest("write_hello")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"hello\n", "the guest's bytes, in order");
    assert!(run.stderr.is_empty());
    assert_eq!(
        run.exit,
        Some(0),
        "the call after the write was answered too"
    );
    assert_eq!(run.syscalls, 2, "the write and the exit");
    assert_eq!(
        run.translations, 2,
        "one entry for the image and one for the instruction after the write"
    );
    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the run ended on the exit call"
    );
}

#[test]
fn the_value_a_call_returns_is_what_the_guest_sees() {
    // Writing to descriptor 9 is `EBADF`, and the guest exits with the low byte
    // of what the call returned, so a status of 247 is the emulator's answer
    // arriving in `X0` and nothing else.
    let image = Image::parse(&guest("write_bad_fd")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.exit, Some(247), "the low byte of -EBADF");
    assert_eq!(run.x0, u64::MAX - 8, "-9, as the guest's X0 holds it");
    assert!(
        run.stdout.is_empty() && run.stderr.is_empty(),
        "nothing was written"
    );
}

#[test]
fn a_second_call_is_located_from_where_the_run_resumed() {
    // Two writes, then an exit. The second write is the one that matters: a
    // locator that replayed the run from the image's entry point would find the
    // first call again, and `cd` would land on descriptor 1 instead of 2.
    let image = Image::parse(&guest("write_twice")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"ab", "the first write went to descriptor 1");
    assert_eq!(run.stderr, b"cd", "and the second to descriptor 2");
    assert_eq!(run.syscalls, 3);
    assert_eq!(run.exit, Some(0));
}

#[test]
fn a_call_that_returns_is_not_the_call_the_run_stopped_on() {
    // The exception the run reports is the last one it stopped at, which is the
    // exit, not the write it answered and continued from.
    let image = Image::parse(&guest("write_hello")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    let exception = run.exception.expect("the run stopped on a call");
    assert_eq!(exception.immediate, 0);
    assert_eq!(exception.symbol.as_deref(), Some("_start+0x18"));
    assert_eq!(
        exception.address,
        Some(image.entry + 0x20),
        "the exit, not the write"
    );
}
