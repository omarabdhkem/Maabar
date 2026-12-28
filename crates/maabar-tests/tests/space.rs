//! Milestone 2: the guest address space.
//!
//! Every loadable segment is mapped, including the bytes beyond the file's end;
//! the stack is mapped where the emulator says it is and the page below it is
//! not; a store outside every region stops the run and is reported with its
//! address. The fixtures are built by `scripts/build-guest.sh` through the same
//! `Once` the milestone tests use, so a test run builds them once.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use maabar_core::{
    run_image, AddressSpace, Backend, Fault, Image, RegionKind, ENGINE_REGION_LIMIT, PAGE_SIZE,
    STACK_SIZE,
};

static BUILD: Once = Once::new();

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

fn image(name: &str) -> Image {
    Image::parse(&guest(name)).expect("parse")
}

/// One loadable segment for [`elf`].
struct Load<'a> {
    vaddr: u64,
    offset: u64,
    file_bytes: &'a [u8],
    memory_size: u64,
    flags: u32,
    align: u64,
}

/// Assemble a minimal ELF64 AArch64 executable around the given segments.
///
/// The header and program headers are written by hand so a test can describe
/// shapes a linker will not produce on demand: overlapping segments, an entry
/// outside the code, an alignment the kernel would reject.
fn elf(entry: u64, loads: &[Load<'_>]) -> Vec<u8> {
    let mut bytes = vec![0u8; 64 + 56 * loads.len()];
    bytes[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
    bytes[4] = 2; // ELFCLASS64
    bytes[5] = 1; // ELFDATA2LSB
    bytes[6] = 1; // EV_CURRENT
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    bytes[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
    bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&entry.to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    bytes[56..58].copy_from_slice(&(loads.len() as u16).to_le_bytes());
    for (index, load) in loads.iter().enumerate() {
        let base = 64 + 56 * index;
        bytes[base..base + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        bytes[base + 4..base + 8].copy_from_slice(&load.flags.to_le_bytes());
        bytes[base + 8..base + 16].copy_from_slice(&load.offset.to_le_bytes());
        bytes[base + 16..base + 24].copy_from_slice(&load.vaddr.to_le_bytes());
        bytes[base + 24..base + 32].copy_from_slice(&load.vaddr.to_le_bytes());
        bytes[base + 32..base + 40].copy_from_slice(&(load.file_bytes.len() as u64).to_le_bytes());
        bytes[base + 40..base + 48].copy_from_slice(&load.memory_size.to_le_bytes());
        bytes[base + 48..base + 56].copy_from_slice(&load.align.to_le_bytes());
        let end = load.offset as usize + load.file_bytes.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[load.offset as usize..end].copy_from_slice(load.file_bytes);
    }
    bytes
}

const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

#[test]
fn every_loadable_segment_is_mapped_and_none_is_dropped() {
    let image = image("store_data");
    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();

    let image_regions: Vec<&maabar_core::Region> = layout.image_regions().collect();
    assert_eq!(
        image_regions.len(),
        image.segments.len(),
        "one region per loadable segment"
    );
    assert_eq!(layout.joined, 0, "these segments do not touch");
    assert_eq!(layout.merged, 0, "these segments do not overlap");
    for (region, segment) in image_regions.iter().zip(&image.segments) {
        assert_eq!(region.base, segment.vaddr);
        assert_eq!(region.size, segment.bytes.len() as u64);
    }

    let code = layout
        .region_at(image.entry)
        .expect("the entry is inside a region");
    assert!(code.executable, "the entry region carries code");
    assert_eq!(code.permissions(), "r-x");

    let data = layout
        .region_at(image.symbol_address("SLOT").expect("SLOT"))
        .expect("the data symbol is inside a region");
    assert!(data.writable, "the data region is writable");
    assert!(!data.executable, "the data region carries no code");
    assert_eq!(data.permissions(), "rw-");
}

#[test]
fn the_stack_is_mapped_where_the_layout_says_and_the_page_below_it_is_not() {
    let image = image("store_data");
    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();

    assert_eq!(layout.stack_top - layout.stack_base, STACK_SIZE as u64);
    assert_eq!(layout.guard_size, PAGE_SIZE);
    assert_eq!(layout.guard_base + PAGE_SIZE, layout.stack_base);
    assert_eq!(space.stack_pointer(), layout.stack_top);

    let stack = layout.region_at(layout.stack_base).expect("stack region");
    assert_eq!(stack.kind, RegionKind::Stack);
    assert_eq!(stack.size, STACK_SIZE as u64);
    assert!(layout.is_mapped(layout.stack_top - 1), "last stack byte");
    assert!(!layout.is_mapped(layout.stack_top), "one past the top");
    assert!(layout.is_guard(layout.guard_base), "guard page");
    assert!(!layout.is_mapped(layout.guard_base), "the guard is not mapped");
    assert!(
        !layout.is_mapped(layout.guard_base - 1),
        "below the guard is not mapped either"
    );
}

#[test]
fn a_data_segment_carries_the_bytes_the_file_supplies() {
    let image = image("store_data");
    let space = AddressSpace::from_image(&image).expect("space");
    let slot = image.symbol_address("SLOT").expect("SLOT");
    let segment = image
        .segments
        .iter()
        .find(|segment| segment.writable)
        .expect("a writable segment");
    assert_eq!(segment.file_size, segment.bytes.len() as u64, "no zero fill");
    assert_eq!(
        space.memory().read_u64(slot).expect("read SLOT"),
        15,
        "the file's first word is 15"
    );
}

#[test]
fn zero_filled_memory_starts_at_zero_and_covers_the_declared_size() {
    let image = image("store_bss");
    let space = AddressSpace::from_image(&image).expect("space");
    let slot = image.symbol_address("slot").expect("slot");
    let segment = image
        .segments
        .iter()
        .find(|segment| segment.writable)
        .expect("a writable segment");
    assert_eq!(segment.file_size, 0, "the file supplies no bytes");
    assert_eq!(segment.bytes.len(), 32, "the segment declares 32 bytes");
    assert_eq!(space.memory().read_u64(slot).expect("read slot"), 0);
    let region = space.layout().region_at(slot).expect("mapped");
    assert_eq!(region.size, 32);
}

#[test]
fn a_store_into_a_mapped_data_segment_is_read_back() {
    let image = image("store_data");
    let slot = image.symbol_address("SLOT").expect("SLOT");
    let run = run_image(&image, None, [slot, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.guest_fault, None);
    assert_eq!(run.x0, 55, "15 from the file plus the 40 the guest stored");
}

#[test]
fn a_store_into_zero_filled_memory_is_read_back() {
    let image = image("store_bss");
    let slot = image.symbol_address("slot").expect("slot");
    let run = run_image(&image, None, [slot, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.x0, 55, "0 from the zero fill plus the 55 the guest stored");
}

#[test]
fn a_guest_can_spill_to_the_stack() {
    let image = image("spill_stack");
    let space = AddressSpace::from_image(&image).expect("space");
    let top = space.layout().stack_top;
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.x0, 55, "the value the guest stored through SP");
    assert_eq!(run.state.sp, top, "the guest put SP back");
}

#[test]
fn a_store_below_the_stack_names_its_address() {
    let image = image("fault_store");
    let space = AddressSpace::from_image(&image).expect("space");
    let guard = space.layout().guard_base;
    let run = run_image(&image, None, [guard, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(run.fault, Fault::GuestFault);
    assert_eq!(
        run.guest_fault,
        Some(maabar_core::GuestFault {
            address: guard,
            width: 8
        }),
        "the fault is located at the address the guest stored to"
    );
}

#[test]
fn a_store_at_the_top_of_the_stack_does_not_fault() {
    let image = image("fault_store");
    let space = AddressSpace::from_image(&image).expect("space");
    let last_word = space.layout().stack_top - 8;
    let run = run_image(&image, None, [last_word, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.fault, Fault::None, "the last stack word is mapped");
    assert_eq!(run.guest_fault, None);
    assert_eq!(run.x0, 0, "the fixture clears X0 after the store");
}

#[test]
fn overlapping_segments_are_merged_and_the_later_bytes_win() {
    let bytes = elf(
        0x1000,
        &[
            Load {
                vaddr: 0x1000,
                offset: 0x200,
                file_bytes: &[1, 2, 3, 4],
                memory_size: 0x10,
                flags: PF_R | PF_X,
                align: 0,
            },
            Load {
                vaddr: 0x1008,
                offset: 0x210,
                file_bytes: &[9, 9, 9, 9],
                memory_size: 8,
                flags: PF_R | PF_W,
                align: 0,
            },
        ],
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();

    assert_eq!(layout.merged, 1, "the second segment overlaps the first");
    let regions: Vec<&maabar_core::Region> = layout.image_regions().collect();
    assert_eq!(regions.len(), 1, "one region carries both segments");
    assert_eq!(regions[0].base, 0x1000);
    assert_eq!(regions[0].size, 0x10, "the union, not just the first segment");
    assert_eq!(regions[0].segments, vec![0, 1]);
    assert_eq!(
        space.memory().read_u64(0x1000).expect("first word"),
        0x0000_0000_0403_0201,
        "the first segment's bytes, zero filled past its file bytes"
    );
    assert_eq!(
        space.memory().read_u64(0x1008).expect("overlap"),
        0x0909_0909,
        "the later segment's bytes win where both describe the same byte"
    );
}

#[test]
fn an_entry_outside_an_executable_segment_is_refused() {
    let bytes = elf(
        0x1000,
        &[Load {
            vaddr: 0x1000,
            offset: 0x200,
            file_bytes: &[0, 0, 0, 0],
            memory_size: 4,
            flags: PF_R | PF_W,
            align: 0,
        }],
    );
    let error = Image::parse(&bytes).expect_err("no executable segment");
    assert!(
        matches!(error, maabar_core::ElfError::EntryNotExecutable { entry } if entry == 0x1000),
        "{error:?}"
    );
}

#[test]
fn a_segment_whose_address_and_offset_disagree_is_refused() {
    let bytes = elf(
        0x200800,
        &[Load {
            vaddr: 0x200800,
            offset: 0x200,
            file_bytes: &[0; 4],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0x1000,
        }],
    );
    let error = Image::parse(&bytes).expect_err("misaligned segment");
    assert!(
        matches!(error, maabar_core::ElfError::MisalignedSegment { .. }),
        "{error:?}"
    );
}

#[test]
fn the_engine_region_limit_is_sixteen_mebibytes() {
    let mut memory = translation_core::GuestMemory::with_stack(PAGE_SIZE as usize).expect("memory");
    memory
        .map_region(0x1000_0000, vec![0; ENGINE_REGION_LIMIT])
        .expect("a region of exactly the limit");
    let error = memory
        .map_region(0x2000_0000, vec![0; ENGINE_REGION_LIMIT + 1])
        .expect_err("one byte over the limit");
    assert!(
        matches!(
            error,
            translation_core::TranslationError::InvalidMemoryRegion { .. }
        ),
        "{error:?}"
    );
}

#[test]
fn a_segment_over_the_engine_limit_is_refused_by_the_loader() {
    let bytes = elf(
        0x1000,
        &[Load {
            vaddr: 0x1000,
            offset: 0x200,
            file_bytes: &[0, 0, 0, 0],
            memory_size: ENGINE_REGION_LIMIT as u64 + 1,
            flags: PF_R | PF_X,
            align: 0,
        }],
    );
    let image = Image::parse(&bytes).expect("parse");
    let error = AddressSpace::from_image(&image).expect_err("too big for one region");
    assert!(
        matches!(error, maabar_core::MaabarError::SegmentTooLarge { .. }),
        "{error:?}"
    );
}
