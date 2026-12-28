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
    // `set_tid_address` answers 1, `prctl` accepts the option it can honour and
    // answers 0, `ioctl` says this is not a terminal (-ENOTTY, +25 makes it 0),
    // and `mprotect`, `sigaltstack` and `rt_sigaction` answer 0. The fixture sums
    // the answers with each made zero when it is right, so a status of 1 says every
    // call returned what it is documented to return.
    let image = Image::parse(&guest("syscall_noops")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.syscalls, 7, "six calls and the exit");
    assert_eq!(run.exit, Some(1), "every answer was the documented one");
    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the run ended on the exit"
    );
}

#[test]
fn a_call_the_table_does_not_hold_still_refuses_by_number() {
    // `read` is not in the table, and the refusal names it rather than returning a
    // zero the guest would act on.
    let image = Image::parse(&guest("syscall_unknown")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("read is not answered");
    let text = error.to_string();
    assert!(text.contains("63"), "{text}");
}
