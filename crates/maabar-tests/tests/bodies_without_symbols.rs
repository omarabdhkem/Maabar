//! The gate for milestone 18: bodies for an image with no symbol table.
//!
//! The loader used to build its bodies from `.symtab`, so a distribution binary - which
//! has neither `.symtab` nor `.dynsym` - had none, and the run stopped before its first
//! instruction. The engine's code map reads FDE starts from `.eh_frame` as well, so the
//! gate is a number: how many bodies the map finds in an image that carries no symbols.
//!
//! It is a test rather than a number read off a screen for the reason a census exists: a
//! count nobody compares is not a guard. The image is the real one - Debian's
//! `busybox-static` for arm64, pinned in `scripts/real-images.lock` and fetched by
//! `scripts/fetch-real-image.sh` - and the test skips rather than fails when it is not on
//! the machine, because the binary is somebody else's and is not committed here.

use std::path::Path;

use maabar_core::Image;

/// The bodies the engine's code map finds in the pinned busybox image.
///
/// Measured at engine `1837cff` (main), which is what `Cargo.toml` pins, and
/// again at `a4f2dbb` (`maabar-pin-4`): the same 39,817 both times.
///
/// The number was 23,518 when the pin was `maabar-pin-2` (`63063c2`). That figure
/// is **recorded, not reproducible at this head**: this tree does not compile
/// against `pin-2` or `pin-3` any more (`ExceptionKind::Undefined` postdates them),
/// so nobody can re-take it here. It is kept because it says what the change did,
/// and it is labelled because a number nobody can re-take is a claim.
///
/// What the change was: body discovery, not a smaller map. `025869c`
/// (`maabar-pin-3`) made an FDE range a body when it begins with an instruction
/// (`331378b`) and made a branch target across a call-site cut a body start
/// (`ed05721`). Both add bodies a symbol-less image could not name before, which is
/// why the number rose by about 70 percent rather than falling. A number that moves
/// without a reason is a finding; this one has a reason and the reason is here.
///
/// It moved again at engine `967b8f3`: 39,817 -> 40,059, and the reason is the
/// engine's own. The walk asks the engine whether a word decodes, so the
/// single-precision rows and `fcvt` that landed in PR #381 make 242 more
/// addresses a body can start at. The count belongs to the pair (image, engine),
/// which is why the pin is named here.
///
/// It is 39,507 since the body walk was cut to the executable sections. The walk
/// bounded itself by the segment, and `PT_LOAD` groups `.text` with `.rodata`, so
/// it read the strings and jump tables behind the last function as code: 552
/// bodies started in `.rodata` and 421 refused words - "uppe", "thun",
/// `0x03020100` - were counted as instructions the engine does not decode. The
/// bodies now stop at the section that contains their start, which is the only
/// boundary the file itself states.
const BUSYBOX_BODIES: usize = 39_507;

#[test]
fn the_pinned_busybox_has_the_bodies_the_engine_found() {
    let path = Path::new("/tmp/busybox-arm64");
    if !path.exists() {
        eprintln!(
            "skipped: {} is not here; run scripts/fetch-real-image.sh",
            path.display()
        );
        return;
    }
    let bytes = std::fs::read(path).expect("the image reads");
    let image = Image::parse(&bytes).expect("the image parses");
    assert!(
        image.symbols.is_empty(),
        "the pinned busybox has no symbol table, which is what makes it the gate"
    );
    let bodies = image.function_bodies().expect("the loader finds bodies");
    assert_eq!(
        bodies.len(),
        BUSYBOX_BODIES,
        "the body count for the pinned busybox image moved"
    );
}

/// A body may not cross the end of the executable section it starts in.
///
/// The segment is not that boundary: `PT_LOAD` groups everything with the same
/// permissions, and in the pinned image `.rodata` follows `.text` inside one
/// executable segment. A walk that only knows segments therefore runs on into the
/// strings and decodes them, which is how a census reported 421 data words as
/// instructions. The section table says where the code ends, so this asserts the
/// walk uses it.
#[test]
fn no_body_crosses_the_end_of_its_code_section() {
    let path = Path::new("/tmp/busybox-arm64");
    if !path.exists() {
        eprintln!(
            "skipped: {} is not here; run scripts/fetch-real-image.sh",
            path.display()
        );
        return;
    }
    let bytes = std::fs::read(path).expect("the image reads");
    let image = Image::parse(&bytes).expect("the image parses");
    assert!(
        !image.code_sections.is_empty(),
        "the image states its executable sections, which is what the bound is"
    );
    let bodies = image.function_bodies().expect("the loader finds bodies");
    let mut crossed = 0usize;
    for body in &bodies {
        let section = image
            .code_sections
            .iter()
            .find(|section| body.address >= section.start && body.address < section.end)
            .expect("every body starts inside an executable section");
        let end = body.address + body.bytes.len() as u64;
        if end > section.end {
            crossed += 1;
        }
    }
    assert_eq!(crossed, 0, "bodies that run past the end of their section");
}
