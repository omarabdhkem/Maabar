//! Milestone 4: the syscall boundary.
//!
//! The engine surfaces an exception instruction rather than answering it: the
//! block leaves with a fault code of its own, the instruction's immediate beside
//! it, and the guest register file as it stood. What a supervisor call means is
//! therefore the emulator's decision, and this milestone makes two of them: the
//! calls that end the run are answered, and every other call is refused by
//! number instead of guessing where the guest would continue.
//!
//! The tests also measure the three fault codes the emulator mirrors from the
//! engine, which exports only its memory and step-budget ones.

mod common;

use common::guest;

use maabar_core::{Fault, Image, MaabarError, run_image};
use translation_core::TranslationError;
use translation_core::arm64::ExceptionKind;

#[test]
fn an_exit_status_comes_from_a_supervisor_call() {
    let image = Image::parse(&guest("exit_status")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");

    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the engine's fourth fault code is a supervisor call"
    );
    let exception = run.exception.expect("the run stopped on an exception");
    assert_eq!(exception.kind, ExceptionKind::SupervisorCall);
    assert_eq!(exception.immediate, 0);
    assert_eq!(exception.symbol.as_deref(), Some("_start"));
    assert_eq!(
        exception.address,
        Some(image.entry + 8),
        "the third instruction of _start"
    );
    assert!(!exception.is_ambiguous(), "one body carries the word");
    assert_eq!(run.exit, Some(42), "the status the guest asked for");
}

#[test]
fn a_supervisor_call_the_table_does_not_hold_is_refused_by_number() {
    let image = Image::parse(&guest("syscall_unknown")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("futex is not implemented");
    match error {
        MaabarError::UnimplementedSyscall { number, site, .. } => {
            assert_eq!(number, 98, "AArch64 Linux's futex");
            assert!(
                site.contains("_start"),
                "the refusal names the body: {site}"
            );
            assert!(site.contains("0x210190"), "and the address: {site}");
        }
        other => panic!("expected an unimplemented call, got {other:?}"),
    }
}

#[test]
fn a_breakpoint_is_reported_with_its_own_kind_and_immediate() {
    let image = Image::parse(&guest("breakpoint")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.fault,
        Fault::Breakpoint,
        "the fifth fault code is a breakpoint, not a supervisor call"
    );
    let exception = run.exception.expect("reported");
    assert_eq!(exception.kind, ExceptionKind::Breakpoint);
    assert_eq!(exception.immediate, 7, "the immediate the encoding carries");
    assert_eq!(exception.address, Some(image.entry));
    assert_eq!(run.exit, None, "a breakpoint does not end a process");
}

#[test]
fn a_halt_is_reported_with_its_own_kind() {
    let image = Image::parse(&guest("halt")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.fault, Fault::Halt, "the sixth fault code is a halt");
    let exception = run.exception.expect("reported");
    assert_eq!(exception.kind, ExceptionKind::Halt);
    assert_eq!(exception.immediate, 0);
}

#[test]
#[ignore = "the fixture's word is UDF #0, which the engine no longer refuses at maabar-pin-4: \
            it decodes as an exception that traps, which is the change that made the two \
            glibc known-answer programs run. The fixture needs a word that is still refused \
            by both backends, and this test then comes back unignored"]
fn an_instruction_both_backends_refuse_is_reported_with_its_symbol() {
    let image = Image::parse(&guest("refused_word")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("UDF #0 is never a valid instruction");
    match error {
        MaabarError::Refused {
            refusal,
            bodies,
            translations,
            engine_entries,
            syscalls,
            steps,
            out_bytes,
            err_bytes,
            syscall_numbers,
            trace,
            error,
        } => {
            let _ = (steps, err_bytes);
            let _ = (&syscall_numbers, &trace);
            assert_eq!(out_bytes, 0, "nothing was written before the refusal");
            assert_eq!(refusal.symbol.as_deref(), Some("_start"));
            assert_eq!(refusal.guest_address(), Some(image.entry));
            // A run that refuses on its first entry has entered the engine once
            // and answered nothing, and it carries the whole code map with it.
            assert_eq!(engine_entries, 1, "the entry, and nothing after it");
            assert_eq!(syscalls, 0, "no call was answered");
            assert_eq!(bodies, 1, "the one body the fixture has");
            assert_eq!(translations, 0, "nothing was called");
            assert!(
                matches!(
                    *error,
                    TranslationError::UnsupportedInstruction {
                        word: 0x0000_0000,
                        offset: 0
                    }
                ),
                "the refusal is the word the image carries: {error:?}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_register_fixture_now_decodes_and_runs() {
    // This fixture's word was refused as `UnsupportedRegister { register: 31 }`
    // until the engine took a field of 31 as the zero register on all three
    // operands. The refusal it used to pin is gone with the gap, so what it pins
    // now is that the word runs; the refusal shape itself is covered by the
    // attribution unit tests, where a register error can be made directly.
    let image = Image::parse(&guest("refused_register")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("the word decodes now");
    assert_eq!(run.syscalls, 1, "the fixture makes one supervisor call");
}

#[test]
fn a_stop_still_carries_what_the_guest_wrote() {
    let image = Image::parse(&guest("write_then_unknown")).expect("parse");
    let error = run_image(&image, None, [0; 6]).expect_err("futex is not implemented");
    match error {
        MaabarError::UnimplementedSyscall { number, stdout, .. } => {
            assert_eq!(number, 98, "AArch64 Linux's futex");
            assert_eq!(
                stdout, b"hello\n",
                "the bytes the guest wrote before the stop ride on the error, \
                 so a run that ends without a report still says what it printed"
            );
        }
        other => panic!("expected an unimplemented call, got {other:?}"),
    }
}
