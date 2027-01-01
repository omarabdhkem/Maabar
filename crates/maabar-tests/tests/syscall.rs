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
    let error = run_image(&image, None, [0; 6]).expect_err("read is not implemented");
    match error {
        MaabarError::UnimplementedSyscall { number, site } => {
            assert_eq!(number, 63, "AArch64 Linux's read");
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
fn an_instruction_both_backends_refuse_is_reported_with_its_symbol() {
    // The fixture's first word is one the engine does not decode, so both
    // backends refuse the body. What is asserted is the report, not the word:
    // a refusal must name the body, its address and the word that caused it.
    // Which words the engine refuses changes with every engine release, so the
    // expected word is read from the image rather than written here.
    let image = Image::parse(&guest("refused_word")).expect("parse");
    let entry = image
        .function_bodies()
        .expect("bodies")
        .into_iter()
        .find(|body| body.address == image.entry)
        .expect("the entry body");
    let word = u32::from_le_bytes(entry.bytes[..4].try_into().expect("4 bytes"));
    let error = run_image(&image, None, [0; 6]).expect_err("the word is not decoded");
    match error {
        MaabarError::Refused {
            symbol,
            guest_address,
            error,
        } => {
            assert_eq!(symbol, "_start");
            assert_eq!(guest_address, image.entry);
            assert!(
                matches!(
                    error,
                    TranslationError::UnsupportedInstruction {
                        word: refused,
                        offset: 0
                    } if refused == word
                ),
                "the refusal is the word the image carries: {error:?}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}
