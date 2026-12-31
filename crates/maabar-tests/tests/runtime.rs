//! Milestone 5: the engine's runtime, measured from the emulator's side.
//!
//! The emulator hands the image's bodies to the engine as a code map and lets
//! `TranslationRuntime` enter it. Two questions that were open when this branch
//! started are settled here by running the engine rather than by reading it:
//! whether the loader has to split a body at its call sites, and who owns the
//! chain's step allowance.

mod common;

use common::guest;

use maabar_core::{Fault, Image, run_image, run_image_with_slots};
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
    // The fixture's panic handler is a body in the code map and nothing calls it, so
    // the run translates the four targets it reaches and not that one. This used to be
    // shown with `sum_blr`, whose callee was never reached because the call through a
    // register was refused; Barzek `23f84a8` makes that call work, so the fixture had
    // to change to one where the unreached body is genuinely unreachable.
    let image = Image::parse(&guest("syscalls_poll")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert!(
        run.bodies
            .iter()
            .any(|body| body.contains("rust_begin_unwind")),
        "the panic handler is in the code map: {:?}",
        run.bodies
    );
    // Eight, not four: the map now holds an entry at every address the run can be handed
    // back to, and a conditional branch whose target leaves its body splits the body at
    // the fall-through - so each of the four reached targets is translated as two units.
    // The property this test is about is unchanged: the panic handler is in the map and
    // is not among them.
    assert_eq!(
        run.translations, 8,
        "the four reached targets, each split at a fall-through, and not the panic handler"
    );
    assert_eq!(run.bodies.len(), 5, "the map carries one body more");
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
    // The runtime dispatches into the block and assigns `pc` itself, so the context
    // says that rather than naming an address: `pc` is private and there is no
    // default, which is what makes every construction say which case it is.
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = space.stack_pointer();
    context.memory = space.memory_mut();
    context.steps = 3;
    let x0 = runtime
        .call(image.entry, &mut context)
        .expect("the unit runs");
    assert_eq!(
        context.fault, 0,
        "the chain returned rather than exhausting a budget"
    );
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

#[test]
fn a_slot_the_loader_binds_makes_a_plt_call_run() {
    // The fixture's `_start` reaches its callee through a slot, the way a PLT
    // stub does. The engine reads the target from the map, so the loader binding
    // the slot is what makes the call resolve, and the call then runs like any
    // other.
    let image = Image::parse(&guest("plt_call")).expect("parse");
    let slot = image.symbol_address("slot").expect("slot");
    let callee = image.symbol_address("accumulate").expect("accumulate");
    let run = run_image_with_slots(&image, None, [0; 6], &[(slot, callee)]).expect("run");
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.x0, 55, "the callee summed 1..=10");
    assert_eq!(run.translations, 1, "the stub and its callee are one unit");
}

#[test]
fn a_plt_call_with_no_slot_is_refused_by_the_slot_address() {
    let image = Image::parse(&guest("plt_call")).expect("parse");
    let slot = image.symbol_address("slot").expect("slot");
    let error = run_image(&image, None, [0; 6]).expect_err("an unbound slot is refused");
    let text = error.to_string();
    assert!(
        text.contains(&format!("0x{slot:x}")),
        "the refusal names the slot: {text}"
    );
    assert!(
        text.contains("did not bind"),
        "and says the loader is what is missing: {text}"
    );
}
