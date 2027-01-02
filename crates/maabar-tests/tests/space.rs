//! Milestone 2: the guest address space.
//!
//! Every loadable segment is mapped, including the bytes beyond the file's end;
//! the stack is mapped where the emulator says it is and the page below it is
//! not; a store outside every region stops the run and is reported with its
//! address. The fixtures are built by `scripts/build-guest.sh` through the same
//! `Once` the milestone tests use, so a test run builds them once.

mod common;

use common::{Load, PF_R, PF_W, PF_X, elf, image};

use maabar_core::{
    AddressSpace, ENGINE_REGION_LIMIT, Fault, Image, PAGE_SIZE, RegionKind, STACK_SIZE, run_image,
};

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
    for segment in &image.segments {
        let region = layout
            .region_at(segment.vaddr)
            .expect("the segment's first byte is inside a region");
        assert_eq!(
            region.base,
            segment.vaddr & !(PAGE_SIZE - 1),
            "a segment lands in the page at or below its own address"
        );
        assert_eq!(region.base % PAGE_SIZE, 0, "regions start on a page");
        assert_eq!(region.size % PAGE_SIZE, 0, "regions are whole pages");
        assert!(
            region.end() >= segment.vaddr + segment.bytes.len() as u64,
            "the region holds every byte the segment describes"
        );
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
    let block = layout.entry_block.as_ref().expect("an entry block");
    assert_eq!(
        space.stack_pointer(),
        block.address,
        "SP is the block, not the top"
    );
    assert_eq!(
        block.address, layout.stack_top,
        "the block starts where the stack region ends, which is where the engine's interpreter starts"
    );

    let stack = layout.region_at(layout.stack_base).expect("stack region");
    assert_eq!(stack.kind, RegionKind::Stack);
    assert_eq!(stack.size, STACK_SIZE as u64);
    assert!(layout.is_mapped(layout.stack_top - 1), "last stack byte");
    assert!(
        layout.is_mapped(layout.stack_top),
        "the entry stack pointer is a mapped address: the argument block is there"
    );
    assert_eq!(
        block.end,
        block.address + 0xf8,
        "the block's own end: four words, twelve auxiliary pairs, the name the vector points at, and the random bytes, with the strings on eight-byte boundaries"
    );
    assert!(
        layout.is_mapped(block.end),
        "the rest of the argument page is mapped, the way a kernel maps the top of its stack"
    );
    assert_eq!(
        space.memory().read_u64(block.end),
        Ok(0),
        "and it reads zero, so a guest that walks past the block reads nothing rather than faulting"
    );
    assert!(
        !layout.is_mapped(block.address + 4096),
        "the page after the argument page is not mapped"
    );
    assert!(layout.is_guard(layout.guard_base), "guard page");
    assert!(
        !layout.is_mapped(layout.guard_base),
        "the guard is not mapped"
    );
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
    assert_eq!(
        segment.file_size,
        segment.bytes.len() as u64,
        "no zero fill"
    );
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
    assert_eq!(region.size, PAGE_SIZE, "32 bytes in the page they fall in");
}

#[test]
fn a_store_into_a_mapped_data_segment_is_read_back() {
    let image = image("store_data");
    let slot = image.symbol_address("SLOT").expect("SLOT");
    let run = run_image(&image, None, [slot, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.guest_fault, None);
    assert_eq!(run.x0, 55, "15 from the file plus the 40 the guest stored");
}

#[test]
fn a_store_into_zero_filled_memory_is_read_back() {
    let image = image("store_bss");
    let slot = image.symbol_address("slot").expect("slot");
    let run = run_image(&image, None, [slot, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.fault, Fault::None);
    assert_eq!(
        run.x0, 55,
        "0 from the zero fill plus the 55 the guest stored"
    );
}

#[test]
fn a_guest_can_spill_to_the_stack() {
    let image = image("spill_stack");
    let space = AddressSpace::from_image(&image).expect("space");
    let entry = space.stack_pointer();
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.fault, Fault::None);
    assert_eq!(run.x0, 55, "the value the guest stored through SP");
    assert_eq!(run.state.sp, entry, "the guest put SP back");
}

#[test]
fn the_entry_stack_pointer_points_at_the_argument_block() {
    // A real `_start` loads `argc` from `[sp]` before it does anything else, so
    // the entry SP has to be an address something is mapped at. The block is the
    // Linux shape: argc, argv terminated by a null, envp terminated by a null,
    // then the auxiliary vector's AT_NULL, with the name above them.
    let image = image("read_sp");
    let space = AddressSpace::from_image(&image).expect("space");
    let block = space.layout().entry_block.as_ref().expect("an entry block");
    assert_eq!(space.stack_pointer(), block.address, "SP is where argc is");
    assert!(block.address < block.end, "the block has bytes");
    assert_eq!(
        space.stack_pointer(),
        space.memory().stack_pointer(),
        "the reference interpreter starts where the run did, or a replay is unsound"
    );

    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.fault, Fault::None, "reading [sp] does not fault");
    assert_eq!(run.x0, 1, "argc");
    assert_eq!(run.state.registers[1], block.argv0, "argv[0]");
    assert_eq!(run.state.sp, block.address, "and SP is still the block");
}

#[test]
fn a_store_below_the_stack_names_its_address() {
    let image = image("fault_store");
    let space = AddressSpace::from_image(&image).expect("space");
    let guard = space.layout().guard_base;
    let run = run_image(&image, None, [guard, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.fault, Fault::GuestFault);
    let fault = run.guest_fault.expect("the fault is located");
    assert_eq!(
        (fault.address, fault.width),
        (guard, 8),
        "the fault is located at the address the guest stored to"
    );
    assert_eq!(
        fault.access,
        maabar_core::Access::Store,
        "the instruction is a store, and the report says so"
    );
    assert!(fault.pc.is_some(), "the engine names the instruction");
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
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();

    assert_eq!(layout.merged, 1, "the second segment overlaps the first");
    let regions: Vec<&maabar_core::Region> = layout.image_regions().collect();
    assert_eq!(regions.len(), 1, "one region carries both segments");
    assert_eq!(regions[0].base, 0x1000);
    assert_eq!(
        regions[0].size, PAGE_SIZE,
        "the union of both segments, mapped as the page they fall in"
    );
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
        None,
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
        None,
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
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let error = AddressSpace::from_image(&image).expect_err("too big for one region");
    assert!(
        matches!(error, maabar_core::MaabarError::SegmentTooLarge { .. }),
        "{error:?}"
    );
}

#[test]
fn a_branch_over_a_local_label_reaches_its_target() {
    // The fixture's `_start` jumps over a label twice: once taken, once not. Its
    // exit status is 9 only when both went the right way, and the run cannot even
    // start if a local label cut the function into two bodies, because the branch
    // would name an address no body of its own holds.
    let image = image("branch_over_label");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.exit,
        Some(9),
        "the taken branch skipped, the other did not"
    );
    assert_eq!(run.syscalls, 1, "the exit, and nothing before it");
}

#[test]
fn a_compare_branch_reaches_an_address_inside_another_body() {
    // Both widths, because they failed differently before Barzek 4166971: the
    // 32-bit form was refused with "branch target address ... was not emitted" and
    // the 64-bit one left through the dispatcher and stopped on a mid-body entry.
    // The target is four bytes past the start of the body on the other side of a
    // supervisor call, which is where a conditional branch spanning a syscall lands.
    for fixture in ["branch_into_body_32", "branch_into_body_64"] {
        let image = image(fixture);
        let run = run_image(&image, None, [0; 6]).expect("run");
        assert_eq!(
            run.exit,
            Some(5),
            "{fixture}: the branch reached its target"
        );
        assert_eq!(
            run.syscalls, 1,
            "{fixture}: the exit, and nothing before it"
        );
    }
}

#[test]
fn a_target_only_a_branch_from_another_body_reaches_is_emitted() {
    // The body that holds the target starts at an unconditional branch, so
    // walking forward from its first instruction never arrives at the target.
    // The branch naming it comes from the other side of the supervisor call, and
    // that is the only way in. Seeding the block starts at the body's first
    // instruction alone leaves the target without a block start of its own, and
    // the run is refused with "branch target address ... was not emitted"; this
    // fixture did exactly that on Barzek a606974, which is what makes it a test.
    let image = image("branch_after_branch");
    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.exit, Some(5), "the branch reached its target");
    assert_eq!(run.syscalls, 1, "the exit, and nothing before it");
}

/// One byte of the guest's memory, as the loader wrote it.
fn byte(space: &AddressSpace, address: u64) -> u8 {
    space
        .memory()
        .regions()
        .find(|(base, bytes)| address >= *base && address < base + bytes.len() as u64)
        .map(|(base, bytes)| bytes[(address - base) as usize])
        .unwrap_or_else(|| panic!("0x{address:x} is not mapped"))
}

/// Eight bytes of the guest's memory, little-endian.
fn word(space: &AddressSpace, address: u64) -> u64 {
    let mut bytes = [0u8; 8];
    for (index, slot) in bytes.iter_mut().enumerate() {
        *slot = byte(space, address + index as u64);
    }
    u64::from_le_bytes(bytes)
}

/// The string at `address`, up to its NUL.
fn text(space: &AddressSpace, address: u64) -> String {
    let mut bytes = Vec::new();
    for offset in 0..256u64 {
        let value = byte(space, address + offset);
        if value == 0 {
            break;
        }
        bytes.push(value);
    }
    String::from_utf8(bytes).expect("utf8")
}

/// The value of one auxiliary vector entry, or zero when it is not there.
fn auxv_value(space: &AddressSpace, auxv: u64, kind: u64) -> u64 {
    for index in 0..32u64 {
        let at = auxv + index * 16;
        let entry = word(space, at);
        if entry == 0 {
            break;
        }
        if entry == kind {
            return word(space, at + 8);
        }
    }
    0
}

#[test]
fn a_duplicated_space_holds_the_same_bytes_and_does_not_share_them() {
    // A fork's child gets its own memory. The copy has to carry what the parent
    // wrote - a copy that dropped it would be a fresh address space rather than a
    // fork - and a store in one of them must not be visible in the other, which is
    // what makes it a copy rather than a shared region.
    let image = image("store_data");
    let mut space = AddressSpace::from_image(&image).expect("space");
    let at = space
        .layout()
        .entry_block
        .as_ref()
        .expect("a block")
        .address;
    space
        .memory_mut()
        .write_u64(at, 0x1122_3344_5566_7788)
        .expect("write");

    let mut copy = space.duplicate().expect("a copy");
    assert_eq!(
        word(&copy, at),
        0x1122_3344_5566_7788,
        "the copy carries the bytes"
    );
    assert_eq!(
        copy.stack_pointer(),
        space.stack_pointer(),
        "and the stack pointer the parent had"
    );
    assert_eq!(
        copy.layout(),
        space.layout(),
        "and the layout it was running in"
    );

    copy.memory_mut().write_u64(at, 0xdead_beef).expect("write");
    assert_eq!(
        word(&space, at),
        0x1122_3344_5566_7788,
        "the parent's bytes are its own"
    );
    assert_eq!(word(&copy, at), 0xdead_beef);
}

#[test]
fn the_exec_path_shares_argv0s_string_only_when_the_bytes_are_the_same() {
    // A kernel points `AT_EXECFN` and `argv[0]` at one string when they are the
    // same bytes, and this does too. The first case is the one that matters for the
    // record: the block of an image the emulator starts must not move because a
    // second image now carries a path of its own.
    let image = image("exit_status");
    let space_with = |execfn: &str| {
        AddressSpace::from_image_with_arguments(
            &image,
            &[b"/second".to_vec(), b"carried".to_vec()],
            &[b"K=V".to_vec()],
            execfn,
        )
        .expect("space")
    };

    let space = space_with("/second");
    let block = space.layout().entry_block.as_ref().expect("a block");
    assert_eq!(
        word(&space, block.address),
        2,
        "argc is how many words came"
    );
    let argv0 = word(&space, block.address + 8);
    let argv1 = word(&space, block.address + 16);
    assert_eq!(word(&space, block.address + 24), 0, "the argv terminator");
    let envp0 = word(&space, block.address + 32);
    assert_eq!(word(&space, block.address + 40), 0, "the envp terminator");
    assert_eq!(text(&space, argv0), "/second");
    assert_eq!(text(&space, argv1), "carried");
    assert_eq!(text(&space, envp0), "K=V");
    assert_eq!(
        auxv_value(&space, block.auxv, 31),
        argv0,
        "AT_EXECFN is the same string as argv[0], not a copy of it"
    );
    assert_eq!(block.argv0, argv0);

    // A path the guest did not repeat in `argv[0]` gets a string of its own, and the
    // guest's own word is left as it was.
    let space = space_with("/other");
    let block = space.layout().entry_block.as_ref().expect("a block");
    let argv0 = word(&space, block.address + 8);
    let execfn = auxv_value(&space, block.auxv, 31);
    assert_ne!(execfn, argv0, "two strings, two pointers");
    assert_eq!(
        text(&space, argv0),
        "/second",
        "the guest's word is untouched"
    );
    assert_eq!(text(&space, execfn), "/other");
    assert_eq!(block.name, "/other", "and the block is named by the path");
}

#[test]
fn the_entry_block_hands_the_guest_an_auxiliary_vector_it_can_read() {
    // The values below are what the guest printed after walking the vector
    // itself, not what the loader believes it wrote: the fixture reads `argc`,
    // skips `argv` and `envp`, and formats whatever pairs it finds.
    let image = image("auxv_walk");
    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();
    let block = layout.entry_block.as_ref().expect("an entry block");
    let headers = image.program_headers.expect("a header table");

    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(
        run.exit,
        Some(0),
        "the fixture found every pair it looks for"
    );
    let text = String::from_utf8(run.stdout.clone()).expect("utf8");
    let field = |letter: char| -> u64 {
        let line = text
            .lines()
            .find(|line| line.starts_with(letter))
            .unwrap_or_else(|| panic!("no {letter} line in {text:?}"));
        let digits = line.split("0x").nth(1).expect("a hex prefix");
        u64::from_str_radix(digits.trim(), 16).expect("hex")
    };

    assert_eq!(
        field('Z'),
        PAGE_SIZE,
        "AT_PAGESZ is the page size the loader guards the stack with"
    );
    assert_eq!(
        field('Z'),
        layout.guard_size,
        "the same number, not a second one"
    );
    assert_eq!(field('P'), block.phdr, "AT_PHDR is where the loader put it");
    assert_ne!(field('P'), 0, "and the table is inside a mapped segment");
    assert_eq!(
        field('E'),
        image.entry,
        "AT_ENTRY is where the image starts"
    );
    assert_eq!(field('N'), headers.count, "AT_PHNUM is how many there are");
    assert_eq!(field('H'), 56, "AT_PHENT is one AArch64 header");
    assert_ne!(field('R'), 0, "AT_RANDOM names bytes that are not all zero");
    assert_eq!(
        field('M'),
        1,
        "a PT_LOAD in that table covers the entry, so the four numbers agree"
    );
}

#[test]
fn a_byte_past_a_segments_page_aligned_end_reads_zero() {
    // The loader maps the page a segment's last byte falls in, so the rest of
    // that page is mapped and zero. busybox's RELRO pass is the case that found
    // this: it asked for a page a segment started in the middle of, and the
    // page-at-a-time layer refused it with ENOMEM.
    let bytes = elf(
        0x1000,
        &[Load {
            vaddr: 0x1000,
            offset: 0x200,
            file_bytes: &[7, 7, 7, 7],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0,
        }],
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let region = space.layout().region_at(0x1000).expect("mapped");
    assert_eq!(region.base, 0x1000);
    assert_eq!(
        region.end(),
        0x2000,
        "one page, because the bytes are in one"
    );
    assert_eq!(byte(&space, 0x1000), 7, "the file's first byte");
    assert_eq!(byte(&space, 0x1003), 7, "the file's last byte");
    for address in [0x1004, 0x1008, 0x1fff] {
        assert_eq!(
            byte(&space, address),
            0,
            "0x{address:x} is inside the mapped page and was never written"
        );
    }
}

#[test]
fn a_byte_past_that_page_still_faults() {
    // Zero fill ends at the page boundary: the next page is not mapped, and a
    // store there is a fault with its address, not a silent zero.
    let bytes = elf(
        0x1000,
        &[Load {
            vaddr: 0x1000,
            offset: 0x200,
            file_bytes: &[0, 0, 0, 0],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0,
        }],
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    assert!(
        space.layout().is_mapped(0x1fff),
        "the last byte of the page"
    );
    assert!(
        !space.layout().is_mapped(0x2000),
        "the page after it is not mapped"
    );
    assert!(
        space.memory().read_u64(0x2000).is_err(),
        "a read past the page is an error, not a zero"
    );
}

#[test]
fn the_padding_of_a_read_only_segment_is_not_writable() {
    // A page picks up padding past the segment it holds, and the padding
    // inherits that segment's permissions: nothing writable was merged into this
    // page, so the region is not writable even though the padding was written by
    // the loader as zero. The engine's memory has no page protection, so this is
    // what the layout says rather than something a store would hit.
    let bytes = elf(
        0x1000,
        &[Load {
            vaddr: 0x1000,
            offset: 0x200,
            file_bytes: &[1, 2, 3, 4],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0,
        }],
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let region = space
        .layout()
        .region_at(0x1f00)
        .expect("the padding is mapped");
    assert!(
        !region.writable,
        "no writable segment contributed to this page"
    );
    assert_eq!(region.permissions(), "r-x");
    assert_eq!(byte(&space, 0x1f00), 0, "and it reads zero");
}

#[test]
fn the_stack_guard_page_still_faults() {
    // Page-aligning the image must not round the guard page away: it sits
    // between the image and the stack, and it is the one page that is present in
    // the layout and not mapped.
    let image = image("fault_store");
    let space = AddressSpace::from_image(&image).expect("space");
    let guard = space.layout().guard_base;
    assert!(space.layout().is_guard(guard));
    assert!(
        !space.layout().is_mapped(guard),
        "the guard page is not mapped"
    );
    assert!(
        !space.layout().is_mapped(guard + PAGE_SIZE - 1),
        "not even its last byte"
    );
    assert_eq!(
        space.layout().region_at(guard),
        None,
        "no region covers the guard page"
    );
    let run = run_image(&image, None, [guard, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.fault, Fault::GuestFault);
    let fault = run.guest_fault.expect("the fault is located");
    assert_eq!((fault.address, fault.width), (guard, 8));
    assert_eq!(fault.access, maabar_core::Access::Store);
    assert!(fault.pc.is_some());
}

#[test]
fn two_segments_in_one_page_make_one_mapping_with_the_union_of_permissions() {
    // Two program headers can describe parts of the same page - a text segment
    // and the read-only data after it, or the last page of one and the first of
    // another. A kernel maps that page once, with both segments' permissions;
    // two overlapping mappings would be a shape the page-at-a-time layer cannot
    // answer for.
    let bytes = elf(
        0x1000,
        &[
            Load {
                vaddr: 0x1000,
                offset: 0x200,
                file_bytes: &[1, 2, 3, 4],
                memory_size: 4,
                flags: PF_R | PF_X,
                align: 0,
            },
            Load {
                vaddr: 0x1800,
                offset: 0x220,
                file_bytes: &[9, 9, 9, 9],
                memory_size: 4,
                flags: PF_R | PF_W,
                align: 0,
            },
        ],
        None,
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let regions: Vec<&maabar_core::Region> = space.layout().image_regions().collect();
    assert_eq!(regions.len(), 1, "one page, one mapping");
    assert_eq!(regions[0].base, 0x1000);
    assert_eq!(regions[0].size, PAGE_SIZE);
    assert_eq!(regions[0].segments, vec![0, 1], "both segments are named");
    assert!(regions[0].executable, "the first segment carries code");
    assert!(regions[0].writable, "the second segment is writable");
    assert_eq!(regions[0].permissions(), "rwx", "the union of both");
    assert_eq!(byte(&space, 0x1000), 1);
    assert_eq!(byte(&space, 0x1800), 9);
    assert_eq!(byte(&space, 0x1900), 0, "and the rest of the page is zero");
}
