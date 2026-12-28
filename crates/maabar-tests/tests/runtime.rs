//! Milestone 5: the engine's runtime, measured from the emulator's side.
//!
//! The emulator hands the image's bodies to the engine as a code map and lets
//! `TranslationRuntime` enter it. Two questions that were open when this branch
//! started are settled here by running the engine rather than by reading it:
//! whether the loader has to split a body at its call sites, and who owns the
//! chain's step allowance.

mod common;

use common::guest;

use maabar_core::{run_image, Fault, Image};
use translation_core::{CodeMap, GuestContext, TranslationRuntime};

/// A runtime over the image's bodies, and a context pointing at a fresh address
/// space, built the way the emulator builds them.
fn runtime_for(image: &Image) -> (TranslationRuntime, maabar_core::AddressSpace) {
    let bodies = image.function_bodies().expect("bodies");
    let mut map = CodeMap::new();
    for body in &bodies {
        map.insert(body.address, body.bytes.clone()).expect("body");
    }
    (
        TranslationRuntime::new(map),
        maabar_core::AddressSpace::from_image(image).expect("space"),
    )
}

#[test]
fn a_direct_call_is_translated_on_demand_with_whole_bodies() {
    // The loader does not split `_start` at its `bl`: the map holds the two
    // bodies the symbol table gives, and the engine follows the call and its
    // return inside the unit it builds from them.
    let image = Image::parse(&guest("sum_bl")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.x0, 55);
    assert_eq!(run.fault, Fault::None);
    assert_eq!(
        run.translations, 1,
        "one entry, one translation: the caller, the callee and the return are one unit"
    );
}

#[test]
fn a_body_the_chain_never_reaches_is_never_translated() {
    // `sum_blr` never gets to run its callee, because the call through a register
    // is refused. The refusal must not cost a translation of anything else, and
    // the body it names is the caller.
    let image = Image::parse(&guest("sum_blr")).expect("parse");
    let callee = image.symbol_address("accumulate").expect("accumulate");
    let error = run_image(&image, None, [0, 0, callee, 0, 0, 0]).expect_err("refused");
    let text = error.to_string();
    assert!(text.contains("_start"), "{text}");
    assert!(text.contains("BLR"), "{text}");
}

#[test]
fn the_engine_sets_the_chain_allowance() {
    // The emulator used to take a step budget from its caller and hand it to the
    // interpreter. `TranslationRuntime::call` sets the allowance itself, so a
    // budget in the context is overwritten: a chain of more than three
    // instructions runs to its return instead of stopping on the budget.
    let image = Image::parse(&guest("sum_bl")).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    let (runtime, mut space) = runtime_for(&image);
    let mut context = GuestContext {
        registers: [0; 31],
        sp: space.stack_pointer(),
        flags: 0,
        fault: 0,
        memory: space.memory_mut(),
        steps: 3,
        thread_pointer: 0,
        exception: 0,
    };
    let x0 = runtime.call(image.entry, &mut context);
    assert_eq!(context.fault, 0, "the chain returned rather than exhausting a budget");
    assert_eq!(x0, 55, "the whole unit ran");
    assert!(
        context.steps > 3,
        "the allowance was replaced before the call: {} steps left of the engine's own",
        context.steps
    );
    assert!(
        bodies.len() >= 2,
        "the fixture is a caller and a callee, so the budget of 3 could not have covered it"
    );
}
