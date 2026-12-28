//! The stack pointer across a body.
//!
//! Two shapes, both taken from the 5.1 MB image rather than invented: a frame that
//! is taken and given back, and the 64-bit compare-and-swap the image's own lazy
//! initialisation runs (`0xc8a07c41` at `0x26d0c4`). The question in both cases is
//! the same and it is not about the result: does the stack pointer the body was
//! entered with come back unchanged?
//!
//! The image's answer was no - `SP` was `0x7ffefffffe10` when its second entry
//! began and `0` when it ended - and these tests put the two candidate mechanisms
//! in front of a test instead of a story.

mod common;

use common::{Load, PF_R, PF_W, PF_X, Sym, elf_with_symbols};

use maabar_core::{AddressSpace, Fault, Image, run_image_observed};

/// The words each fixture runs, in order.
const FRAME: [u32; 6] = [
    0xd101_03ff, // sub sp, sp, #0x40
    0x9101_03ff, // add sp, sp, #0x40
    0xd280_0ba8, // mov x8, #93
    0xd280_0000, // mov x0, #0
    0xd400_0001, // svc #0
    0xd503_201f, // nop, so the body ends on a word the loader keeps
];

/// `mov x2, #0x3000`; compare `x0` against `[x2]`, store `x1` on a match, and exit.
const CAS: [u32; 8] = [
    0xd286_0002, // mov x2, #0x3000 (the data slot, which starts at zero)
    0xd280_0000, // mov x0, #0   (the compare value; the slot starts zero)
    0xd280_0021, // mov x1, #1   (the value stored on a match)
    0xc8a0_7c41, // cas x1, x0, [x2]
    0xd280_0ba8, // mov x8, #93
    0xd280_0000, // mov x0, #0
    0xd400_0001, // svc #0
    0xd503_201f, // nop
];

/// The same, with a compare value that cannot match.
const CAS_MISS: [u32; 8] = [
    0xd286_0002, // mov x2, #0x3000
    0xd280_00e0, // mov x0, #7   (no slot holds seven)
    0xd280_00a1, // mov x1, #5   (a value that is nowhere in the stack)
    0xc8a0_7c41, // cas x1, x0, [x2]
    0xd280_0ba8, // mov x8, #93
    0xd280_0000, // mov x0, #0
    0xd400_0001, // svc #0
    0xd503_201f, // nop
];

fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The data slot the compare-and-swap targets, and the word it starts with.
const SLOT: u64 = 0x3000;

fn image(words: &[u32]) -> (Image, u64) {
    let code = words_to_bytes(words);
    let size = code.len() as u64;
    let load = Load {
        vaddr: 0x2000,
        offset: 0x200,
        file_bytes: &code,
        memory_size: size,
        flags: PF_R | PF_X,
        align: 0,
    };
    let data = Load {
        vaddr: SLOT,
        offset: 0x400,
        file_bytes: &[0u8; 8],
        memory_size: 8,
        flags: PF_R | PF_W,
        align: 0,
    };
    let bytes = elf_with_symbols(
        0x2000,
        &[load, data],
        &[Sym {
            name: "_start",
            value: 0x2000,
            size,
        }],
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    (image, space.stack_pointer())
}

#[test]
fn a_frame_taken_and_given_back_leaves_the_stack_pointer_where_it_was() {
    // The image's own words for the frame: `sub sp, sp, #0x40` then
    // `add sp, sp, #0x40`. If the lowering keeps the stack pointer in a register
    // file slot and restores it from a slot nothing wrote, this is where it shows.
    let (image, entry_sp) = image(&FRAME);
    let run = run_image_observed(&image, None, [0; 6], &[], None, &[]).expect("run");
    assert_eq!(
        run.fault,
        Fault::SupervisorCall,
        "the run ended on the exit"
    );
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.state.sp, entry_sp,
        "the frame was taken and given back, so the stack pointer is where it started"
    );
}

#[test]
fn a_compare_and_swap_that_matches_does_not_move_the_stack_pointer() {
    // The image's own word 0xc8a07c41, with a compare value that matches the zero
    // the slot holds. The store must land - which the peek proves - and the stack
    // pointer must be untouched, because the CAS names its address in a register.
    let (image, entry_sp) = image(&CAS);
    let run = run_image_observed(&image, None, [0; 6], &[], None, &[SLOT]).expect("run");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.state.sp, entry_sp,
        "a compare-and-swap is not a stack operation"
    );
    assert_eq!(
        run.peeks,
        vec![(SLOT, Some(1))],
        "the match stored the new value into the slot"
    );
}

#[test]
fn a_compare_and_swap_that_misses_does_not_move_the_stack_pointer() {
    // The mismatch case: the compare value is seven and the slot holds zero, so the
    // store must not happen and X0 must come back holding what was there.
    let (image, entry_sp) = image(&CAS_MISS);
    let run = run_image_observed(&image, None, [0; 6], &[], None, &[SLOT]).expect("run");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.state.sp, entry_sp,
        "a compare-and-swap is not a stack operation"
    );
    assert_eq!(
        run.peeks,
        vec![(SLOT, Some(0))],
        "the miss left the slot alone"
    );
}

/// The image's `0xc85f7c40` at `0x26d0d0`, which is `ldxr x0, [x2]` - the load half of a
/// load-exclusive/store-exclusive pair, not a compare-and-swap. The engine's decode mask
/// for `CompareAndSwap` does not look at bits 23:21, so it swallows the load-exclusive
/// group and decodes this word as a compare-and-swap with `Rs = 31`.
const CAS_ZERO_REG: [u32; 8] = [
    0xd286_0002, // mov x2, #0x3000 (the slot starts at zero)
    0xc85f_7c40, // cas xzr, x0, [x2]: compare the slot with zero, store x0
    0xd280_0ba8, // mov x8, #93
    0xd280_0000, // mov x0, #0
    0xd400_0001, // svc #0
    0xd503_201f, // nop
    0xd503_201f, // nop
    0xd503_201f, // nop
];

/// The same misdecoded shape with a value to store, so a store that lands is visible. This
/// word is built for the test rather than taken from the image.
const CAS_ZERO_REG_STORE: [u32; 8] = [
    0xd286_0002, // mov x2, #0x3000
    0xd280_0021, // mov x1, #1
    0xc89f_7c41, // cas xzr, x1, [x2]: compare the slot with zero, store x1
    0xd280_0ba8, // mov x8, #93
    0xd280_0000, // mov x0, #0
    0xd400_0001, // svc #0
    0xd503_201f, // nop
    0xd503_201f, // nop
];

#[test]
#[ignore = "red on engine 0f7b102: a load-exclusive is decoded as a compare-and-swap with Rs = 31, and the lowering writes the frame's SP slot; un-ignore when the engine fix lands"]
fn a_load_exclusive_word_does_not_move_the_stack_pointer() {
    // Two engine faults meet in this one word: the decode mask takes `ldxr x0, [x2]` for a
    // compare-and-swap, and the lowering then reads and writes `Rs = 31` through
    // `register_offset(31)`, which is `31 * 8` - the same offset the frame keeps the guest
    // stack pointer at. So a load turns into a write to the stack pointer.
    //
    // Whatever the word is finally decoded as, the assertion holds: it names its address in
    // a register, so it is not a stack operation.
    let (image, entry_sp) = image(&CAS_ZERO_REG);
    let run = run_image_observed(&image, None, [0; 6], &[], None, &[SLOT]).expect("run");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.state.sp, entry_sp,
        "a compare against the zero register is not a stack operation"
    );
}

#[test]
#[ignore = "red on engine 0f7b102: a load-exclusive is decoded as a compare-and-swap with Rs = 31, and the lowering writes the frame's SP slot; un-ignore when the engine fix lands"]
fn the_store_that_follows_stores_and_leaves_the_stack_pointer() {
    let (image, entry_sp) = image(&CAS_ZERO_REG_STORE);
    let run = run_image_observed(&image, None, [0; 6], &[], None, &[SLOT]).expect("run");
    assert_eq!(run.exit, Some(0));
    assert_eq!(
        run.state.sp, entry_sp,
        "a compare against the zero register is not a stack operation"
    );
    assert_eq!(
        run.peeks,
        vec![(SLOT, Some(1))],
        "the slot held zero, so the compare matched and the store landed"
    );
}
