//! Milestone 1: the seam between the emulator and the engine, both halves.
//!
//! Half one: a freestanding AArch64 ELF whose entry calls a second function,
//! loaded by this emulator's own loader, translated by the engine, with the
//! guest X0 compared against the same computation on the host.
//!
//! Half two: what the engine refuses is caught and reported by name. At the
//! engine commit pinned here an indirect call is refused at translation, and
//! milestone 4's tests cover a refusal both backends make.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use maabar_core::{Fault, Image, MaabarError, run_image};
use translation_core::TranslationError;

static BUILD: Once = Once::new();

/// What the guest computes, computed on the host: 1 + 2 + ... + 10.
fn host_sum(limit: u64) -> u64 {
    (1..=limit).sum()
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn guest(name: &str) -> Vec<u8> {
    let root = repository_root();
    let path = root.join("guest/bin").join(format!("{name}.elf"));
    BUILD.call_once(|| {
        // Through `sh`, not by executing the file: a clone may not carry the
        // executable bit, and the build must not depend on it.
        let status = Command::new("sh")
            .arg(root.join("scripts/build-guest.sh"))
            .current_dir(&root)
            .status()
            .expect(
                "run scripts/build-guest.sh (needs rustc with the aarch64-unknown-none target)",
            );
        assert!(status.success(), "guest fixture build failed");
    });
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn loader_reads_the_freestanding_image() {
    let image = Image::parse(&guest("sum_bl")).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    let names: Vec<&str> = bodies.iter().map(|body| body.name.as_str()).collect();
    // `_start` is cut after its call, because the instruction the callee returns
    // to has to be an address the code map names as a body: the engine enters
    // only a body start, and a return is a branch to that address.
    assert_eq!(names, ["_start", "_start+0x14", "accumulate"]);
    assert_eq!(image.entry, image.symbol_address("_start").expect("_start"));
    assert_eq!(
        bodies[0].bytes.len(),
        20,
        "_start is five instructions, up to and including the call"
    );
    assert_eq!(bodies[1].bytes.len(), 8, "the two instructions after it");
    assert_eq!(bodies[2].bytes.len(), 20, "accumulate is five instructions");
}

#[test]
fn translated_path_matches_the_host() {
    let image = Image::parse(&guest("sum_bl")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.fault, Fault::None, "the chain must return, not fault");
    assert_eq!(
        run.translations, 1,
        "the caller and its callee are one unit, entered once"
    );
    assert_eq!(run.x0, host_sum(10));
    assert_eq!(run.x0, 55);
}

#[test]
fn the_two_engine_paths_agree_on_the_same_unit() {
    use translation_core::{
        InterpreterBackend, MAX_EXECUTION_STEPS, TranslationUnit, TranslatorBackend, UnitBody,
    };

    let image = Image::parse(&guest("sum_bl")).expect("parse");
    let bodies = image.function_bodies().expect("bodies");
    let unit_bodies: Vec<UnitBody<'_>> = bodies
        .iter()
        .map(|body| UnitBody {
            address: body.address,
            code: body.bytes.as_slice(),
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, image.entry);

    let translated = TranslatorBackend::new()
        .translate_unit(&unit)
        .expect("translator");
    assert!(translated.code().is_some());

    let interpreted = InterpreterBackend::new()
        .translate_unit(&unit)
        .expect("interpreter");
    let plan = interpreted.execution_plan().expect("plan").clone();

    let mut space = maabar_core::AddressSpace::from_image(&image).expect("space");
    let state = plan
        .execute_with_state([0; 6], space.memory_mut(), MAX_EXECUTION_STEPS)
        .expect("interpreted run");
    assert_eq!(state.result, host_sum(10));
}

#[test]
fn an_indirect_call_is_refused_by_the_engine_by_name() {
    // At the engine commit this repository pins, a call through a register is
    // refused when the unit is translated: the engine resolves those through
    // its runtime, which the emulator does not use yet. The refusal names the
    // mnemonic, the register and the offset, which is what a person needs.
    let image = Image::parse(&guest("sum_blr")).expect("parse");
    let callee = image.symbol_address("accumulate").expect("accumulate");
    let error = run_image(&image, None, [0, 0, callee, 0, 0, 0])
        .expect_err("the translator refuses a call through a register");
    match error {
        MaabarError::Refused { refusal, error, .. } => {
            // The engine's indirect-call error names the register and the offset and
            // no word, so the emulator cannot say which body it was in: an offset
            // alone matches every body long enough to hold it. Naming one would be a
            // guess, and this fixture has a single body that would make the guess
            // look right.
            assert_eq!(refusal.symbol, None, "the engine named no body");
            assert_eq!(refusal.guest_address(), None, "and so no address");
            assert_eq!(refusal.register, Some(2), "the register the loader filled");
            assert_eq!(refusal.offset, 16, "the fifth instruction of _start");
            match error {
                TranslationError::IndirectCall {
                    mnemonic,
                    register,
                    offset,
                } => {
                    assert_eq!(mnemonic, "BLR");
                    assert_eq!(register, 2, "the register the loader filled");
                    assert_eq!(offset, 16, "the fifth instruction of _start");
                }
                other => panic!("expected an indirect call, got {other:?}"),
            }
        }
        other => panic!("expected the indirect call's refusal, got {other:?}"),
    }
}

#[test]
fn a_file_that_is_not_an_image_is_refused() {
    let error = Image::parse(b"not an elf at all").expect_err("must not parse");
    assert!(matches!(error, maabar_core::ElfError::Truncated { .. }));
}
