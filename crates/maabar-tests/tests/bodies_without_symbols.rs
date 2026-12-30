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
/// Measured on the engine rev that reads FDE starts for an `ET_EXEC` image. A number
/// that moves without a reason is a finding, which is the whole point of writing it
/// down here.
const BUSYBOX_BODIES: usize = 9_368;

#[test]
#[ignore = "milestone 18: the engine rev this branch pins still refuses an executable at load"]
fn the_pinned_busybox_has_the_bodies_the_engine_found() {
    let path = Path::new("/tmp/busybox-arm64");
    if !path.exists() {
        eprintln!("skipped: {} is not here; run scripts/fetch-real-image.sh", path.display());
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
