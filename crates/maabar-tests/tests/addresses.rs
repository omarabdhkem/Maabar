//! Where the image says it is.
//!
//! Every other fixture in this tree is linked at a base the linker chose, so a loader
//! that placed segments at a base of its own choosing would pass all of them. The
//! `fixed_addresses` fixture is linked at `0x400000` - the address busybox's first
//! `PT_LOAD` names - so these two tests say what a real executable needs: the address
//! space maps the image at the addresses in its own headers, and a guest reading a
//! byte from its own segment reads the byte the image put there.

mod common;

use common::guest;

use maabar_core::{AddressSpace, Image, run_image};

#[test]
fn an_image_is_mapped_where_its_headers_say() {
    let image = Image::parse(&guest("fixed_addresses")).expect("parse");
    let space = AddressSpace::from_image(&image).expect("the image maps");

    // A kernel maps pages, so the region a segment lands in starts at the page
    // boundary at or below its own address. What the test says is unchanged: the
    // base is the image's, not one the loader picked.
    let page = |address: u64| address & !(maabar_core::PAGE_SIZE - 1);
    let mut said: Vec<u64> = image
        .segments
        .iter()
        .map(|segment| page(segment.vaddr))
        .collect();
    said.sort_unstable();
    said.dedup();
    let mut mapped: Vec<u64> = space
        .layout()
        .image_regions()
        .map(|region| region.base)
        .collect();
    mapped.sort_unstable();

    assert_eq!(
        mapped, said,
        "the mapped bases are the image's own pages, not a base the loader picked"
    );
    assert_eq!(image.entry, 0x400000, "the fixture is linked where it says");
    assert!(
        mapped.contains(&0x400000),
        "the executable segment is at 0x400000: {mapped:x?}"
    );
}

#[test]
fn a_guest_reads_a_byte_from_its_own_segment() {
    // The marker byte is 7 and the fixture exits with what it read, so a run that
    // reaches its own data at its own address exits 7. A loader that placed the
    // segment somewhere else would leave the guest reading a page that is not there.
    let image = Image::parse(&guest("fixed_addresses")).expect("parse");
    let run = run_image(&image, None, [0; 6]).expect("the run reaches the exit");
    assert_eq!(
        run.exit,
        Some(7),
        "the marker byte, read from the image's own segment"
    );
}
