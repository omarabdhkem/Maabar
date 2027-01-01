//! Milestone 10: the calls a real program makes before it prints.
//!
//! The unit tests in `maabar_core::syscall` prove what each call answers. These
//! prove the other half: that the guest continues after a call with that answer in
//! `X0`, by running a fixture that checks each answer and reports the result in its
//! exit status.

mod common;

use common::guest;

use maabar_core::{Fault, Image, run_image};

#[test]
fn a_guest_continues_with_the_answer_each_call_returned() {
    // `set_tid_address` answers 1, `prctl` sets a name and reads it back, both
    // answering 0 and the sixteen bytes compared without a branch, `ioctl` says this is not a terminal (-ENOTTY, +25 makes it 0),
    // and `mprotect`, `sigaltstack` and `rt_sigaction` answer 0. The fixture sums
    // the answers with each made zero when it is right, so a status of 1 says every
    // call returned what it is documented to return.
    let image = Image::parse(&guest("syscall_noops")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.syscalls, 8, "seven calls and the exit");
    assert_eq!(run.exit, Some(1), "every answer was the documented one");
    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the run ended on the exit"
    );
}

#[test]
fn a_call_answered_inside_a_function_that_returns_continues_after_it() {
    // The shape of every libc wrapper that calls a syscall and returns: two
    // functions, each writing a line, and the second reached only if the first
    // return went where the guest put it. A resume that enters the engine as a
    // fresh chain root loses X30 on the way, so the `ret` after the write goes to
    // zero and the run ends silently with one line written and no exit status.
    let image = Image::parse(&guest("resume_after_syscall")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.stdout, b"A\nB\n",
        "both calls answered and both returns landed"
    );
    assert_eq!(run.syscalls, 3, "two writes and the exit");
    assert_eq!(run.exit, Some(0));
}

#[test]
fn writev_assembles_buffers_that_live_in_two_different_regions() {
    // The vector names "hello" in the image's code region and "world\n" in its
    // data region, which the loader maps separately. A writev that assumed one
    // contiguous image would read the second buffer from the wrong place.
    let image = Image::parse(&guest("writev_regions")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"helloworld\n", "both buffers, in order");
    assert_eq!(run.syscalls, 2, "the writev and the exit");
    assert_eq!(run.exit, Some(11), "the low byte of what writev returned");
}

#[test]
fn the_calls_that_describe_the_process_answer_with_what_is_true_here() {
    // lseek on a stream is ESPIPE, uname names aarch64, getrlimit and prlimit64
    // report the stack the loader actually maps, gettimeofday gives a real wall
    // clock and set_robust_list is bookkeeping. The exit status is the number of
    // the first check that failed.
    let image = Image::parse(&guest("syscalls_meta")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.exit, Some(0), "every check held");
    assert_eq!(run.syscalls, 7, "six checks and the exit");
    assert!(run.stdout.is_empty(), "none of these calls writes anything");
}

#[test]
fn bytes_written_from_a_function_called_at_exit_still_come_out() {
    // The shape libc uses once it decides stdout is not a terminal: the write
    // happens at the flush, several frames deep and after everything else. Six
    // calls unwind before the bytes leave, and the exit is `exit_group`.
    let image = Image::parse(&guest("write_at_exit")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.stdout, b"late\n", "the bytes, from the nested call");
    assert_eq!(
        run.syscalls, 2,
        "the write and the exit, and nothing before them"
    );
    assert_eq!(run.exit, Some(0));
}

#[test]
fn the_descriptor_table_closes_duplicates_and_reports_its_streams() {
    // Seven calls in a row: close(2), a write to the closed descriptor that must
    // be EBADF, dup(1) into the free slot, a write through it that must reach
    // standard output, fstat(1) with a character-device mode, fcntl(1, F_GETFD),
    // and read(0) as end of file. The exit status is the number of the first check
    // that failed, so zero means all seven held.
    let image = Image::parse(&guest("syscalls_fd")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.exit, Some(0), "every check held");
    assert_eq!(run.stdout, b"y\n", "the bytes written through the copy");
    assert_eq!(run.syscalls, 8, "seven checks and the exit");
    // One entry for the process, then one for each call the emulator came back
    // from: the last call is the exit, which it does not come back from.
    assert_eq!(run.engine_entries, 8, "an entry per call that returned");
}

#[test]
fn a_call_the_table_does_not_hold_still_refuses_by_number() {
    // `futex` is not in the table, and the refusal names it rather than returning a
    // zero the guest would act on.
    let image = Image::parse(&guest("syscall_unknown")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("futex is not answered");
    let text = error.to_string();
    assert!(text.contains("98"), "{text}");
}

#[test]
fn a_poll_reports_the_stream_writable_and_nothing_readable() {
    // Three `ppoll` calls and the exit. The exit status is the number of the first
    // check that failed: 1 if standard output does not come back writable, 2 if a
    // zero timeout reports input the emulator never has, 3 if a descriptor that is
    // not open does not come back `POLLNVAL`. At Barzek `a606974` this fixture was
    // refused outright at `0x2102ac` with `branch target address ... was not
    // emitted`, so it is a test and not a decoration.
    let image = Image::parse(&guest("syscalls_poll")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.exit, Some(0), "all three checks held");
    assert_eq!(run.syscalls, 4, "three polls and the exit");
}
