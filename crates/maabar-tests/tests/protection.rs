//! `PROT_NONE`: the one protection bit this emulator enforces.
//!
//! The engine's guest memory is a plain byte region with no page protection, so
//! a page it holds cannot refuse a store. Enforcing `PROT_NONE` therefore means
//! taking the page out of the engine, and these tests are what says the page is
//! really gone: a store into it faults at the guest's own address, the run does
//! not reach its own exit, and a page protected and protected back still holds
//! what the guest wrote.
//!
//! The fixture that faults ends with `mov x0, #7` on the path that would be
//! taken if the store were allowed, so "the run ended on a guest fault" is a
//! claim that can be false: at `880d926`, before this, the same image ran to
//! that exit and answered 7.

mod common;

use common::guest;

use maabar_core::{Fault, Image, run_image};

/// The address the guest's `mmap` was answered with, out of the run's own log.
fn mapped(run: &maabar_core::Run) -> u64 {
    run.syscall_log
        .iter()
        .find(|call| call.number == 222)
        .map(|call| call.result)
        .expect("the fixture maps a page before it protects one")
}

#[test]
fn a_store_into_a_page_protected_none_faults_at_the_guests_own_address() {
    let image = Image::parse(&guest("prot_none_fault")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");

    let address = mapped(&run);
    assert_eq!(
        run.fault,
        Fault::GuestFault,
        "the store after the mprotect did not fault"
    );
    // The engine reports the address of the access it could not make, which is
    // the guest's own store address and not the page's start: the two are the
    // same here because the fixture stores at offset zero. `guest_fault` is
    // empty because nothing had to be replayed to find it - the engine knew.
    assert_eq!(
        run.chain_exit,
        Some(address),
        "the fault is at the store's address"
    );
    assert_eq!(
        run.exit, None,
        "the run reached its own exit, so the protected page accepted a store"
    );
}

#[test]
fn a_page_protected_and_protected_back_holds_what_it_held() {
    let image = Image::parse(&guest("prot_none_round_trip")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.exit,
        Some(0),
        "the round trip reported which step failed, or 0 when none did"
    );
    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the run ended on the guest's own exit"
    );
    assert_eq!(run.syscalls, 4, "the mmap, two mprotects and the exit");
}
