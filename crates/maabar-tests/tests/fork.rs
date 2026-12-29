//! `fork`: one process becomes two, and each side sees its own.
//!
//! The fixture makes a pipe, forks, and then the two sides disagree on purpose. The
//! child writes `child\n` into the pipe, sets a word in its own data segment, and
//! exits 7. The parent reads the pipe, writes what it read to standard output, checks
//! that its own copy of that word is still zero, and exits 9.
//!
//! So one run says three things at once: the child ran at all (there is a child in
//! the report with a status), the descriptors are shared (the parent read the child's
//! bytes), and the memory is not (the parent's word is its own). A fork that copied
//! the objects would leave the parent reading an empty pipe; a fork that shared the
//! memory would leave it reading the child's one.

mod common;

use common::guest;

use maabar_core::{Image, run_image};

#[test]
fn a_child_writes_into_the_pipe_its_parent_reads() {
    let image = Image::parse(&guest("fork_child")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("the run reaches the parent's own exit");
    assert_eq!(
        run.stdout, b"child\n",
        "the child's bytes, out of the pipe the parent read"
    );
    assert_eq!(run.exit, Some(9), "the parent's own status");
    assert_eq!(
        run.children,
        vec![(2, Some(7))],
        "one child, pid 2, exited 7"
    );
}

#[test]
fn the_child_s_own_calls_are_in_the_run_s_log() {
    // A run is the whole of what happened, not the parent's half of it: the fork, the
    // child's write and its exit, then the parent's read, write and exit.
    let image = Image::parse(&guest("fork_child")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    let numbers: Vec<u64> = run
        .syscall_log
        .iter()
        .map(|call| call.number)
        .filter(|number| matches!(number, 220 | 63 | 64 | 93))
        .collect();
    assert_eq!(
        numbers,
        vec![220, 64, 93, 63, 64, 93],
        "the fork, the child's write and exit, then the parent's read, write and exit"
    );
    assert_eq!(
        run.syscalls,
        run.syscall_log.len(),
        "the count and the log are the same run"
    );
}

#[test]
fn a_wait_reaps_the_status_and_a_second_wait_is_echild() {
    // The whole of what a program that forks relies on, in one run: the wait names the
    // child, the status decodes to the code the child exited with, and the second wait
    // answers ECHILD rather than the same status again. A zombie that could be reaped
    // twice would make a program loop for ever on a child that is already gone.
    let image = Image::parse(&guest("fork_wait")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("the run reaches the parent's own exit");
    assert_eq!(
        run.exit,
        Some(9),
        "the parent checked the pid, the status, the second wait and the pipe"
    );
    assert_eq!(run.stdout, b"child\n", "and read what the child wrote");
    assert_eq!(run.children, vec![(2, Some(7))], "one child, exited 7");
}

#[test]
fn a_wait_with_no_child_answers_echild() {
    // A wait from a process that never forked: -10, and the run continues rather than
    // stopping, because a program that waits and is told there is nothing to wait for
    // can act on that.
    let image = Image::parse(&guest("wait_no_child")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.exit,
        Some(0),
        "the wait answered ECHILD and the guest exited 0"
    );
    assert!(run.children.is_empty(), "there was nothing to fork");
}

#[test]
fn a_wait_for_a_pid_that_is_not_a_child_answers_echild() {
    let image = Image::parse(&guest("wait_other_pid")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.exit,
        Some(0),
        "the wait answered ECHILD for a pid it does not have"
    );
}
